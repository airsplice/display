//! Opaque pictures as 4:2:0 planes, for GPUI to convert to RGB on the GPU.
//!
//! On Linux, airsplice-common's GPUI draws a `YuvImage` (a luma plane and
//! an interleaved chroma plane) into textures it keeps and reuses while
//! the pictures keep their size, at 1.5 bytes a pixel. An image is uploaded
//! as BGRA, 4 bytes a pixel, into a new texture each time. So a received
//! picture is turned into planes on the receiving thread, and the UI thread
//! still only swaps an `Arc`. `YuvImage` has no alpha: a picture with any
//! pixel not opaque (graphics with a key) stays an image.
//!
//! The planes are BT.709 at full range (0 to 255 for luma and chroma), so
//! the trip from the receiver's BGRA and back loses as little as 8 bits
//! allow. [`MATRIX`] is the GPU's way back.

use rayon::prelude::*;

/// BT.709's weights of red and blue in luma.
const KR: f32 = 0.2126;
const KB: f32 = 0.0722;
const KG: f32 = 1.0 - KR - KB;

/// Fixed point for the conversion: 16 fractional bits.
const ONE: i32 = 1 << 16;

/// Each of R, G, B's share of Y, Cb and Cr, in 16-bit fixed point.
const fn q(x: f32) -> i32 {
    (x * ONE as f32 + if x < 0.0 { -0.5 } else { 0.5 }) as i32
}
const Y_R: i32 = q(KR);
const Y_G: i32 = q(KG);
const Y_B: i32 = q(KB);
const CB_R: i32 = q(-KR / (2.0 * (1.0 - KB)));
const CB_G: i32 = q(-KG / (2.0 * (1.0 - KB)));
const CB_B: i32 = q(0.5);
const CR_R: i32 = q(0.5);
const CR_G: i32 = q(-KG / (2.0 * (1.0 - KR)));
const CR_B: i32 = q(-KB / (2.0 * (1.0 - KR)));

/// Four columns mapping (Y, Cb, Cr, 1), each read as 0 to 1, to
/// (R, G, B, 1): the inverse of what [`nv12_from_bgra`] writes, as
/// `gpui::YuvImage::new` takes it.
pub const MATRIX: [[f32; 4]; 4] = {
    let rv = 2.0 * (1.0 - KR);
    let bu = 2.0 * (1.0 - KB);
    let gu = bu * KB / KG;
    let gv = rv * KR / KG;
    let mid = 128.0 / 255.0;
    [[1.0, 1.0, 1.0, 0.0], [0.0, -gu, bu, 0.0], [rv, -gv, 0.0, 0.0], [-rv * mid, (gu + gv) * mid, -bu * mid, 1.0]]
};

/// Whether every pixel of a BGRA picture is opaque.
pub fn opaque(bgra: &[u8]) -> bool {
    bgra.par_chunks(64 * 1024).all(|c| c.as_chunks::<4>().0.iter().all(|p| p[3] == 255))
}

/// A BGRA picture, rows packed, as NV12: a luma byte for each pixel, rows
/// packed, then a Cb, Cr pair for each 2x2 block (rows of
/// `width.div_ceil(2)` pairs, `height.div_ceil(2)` rows), the average of
/// the pixels in it. `None` if the buffer is not `width * height` pixels
/// or any pixel is not opaque.
pub fn nv12_from_bgra(bgra: &[u8], width: usize, height: usize) -> Option<(Vec<u8>, Vec<u8>)> {
    if width == 0 || height == 0 || bgra.len() != width * height * 4 || !opaque(bgra) {
        return None;
    }
    let cw = width.div_ceil(2);
    let mut y = vec![0u8; width * height];
    let mut cb_cr = vec![0u8; cw * height.div_ceil(2) * 2];
    // A band of two rows of luma and the chroma row they share.
    y.par_chunks_mut(width * 2).zip(cb_cr.par_chunks_mut(cw * 2)).zip(bgra.par_chunks(width * 8)).for_each(|((y, c), rows)| {
        let rows: Vec<&[u8]> = rows.chunks(width * 4).collect();
        for (r, row) in rows.iter().enumerate() {
            for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
                let (b, g, r_) = (p[0] as i32, p[1] as i32, p[2] as i32);
                y[r * width + x] = ((Y_R * r_ + Y_G * g + Y_B * b + ONE / 2) >> 16) as u8;
            }
        }
        for cx in 0..cw {
            let (mut sb, mut sg, mut sr, mut n) = (0, 0, 0, 0);
            for row in &rows {
                for x in [cx * 2, cx * 2 + 1] {
                    if let Some(p) = row.get(x * 4..x * 4 + 4) {
                        sb += p[0] as i32;
                        sg += p[1] as i32;
                        sr += p[2] as i32;
                        n += 1;
                    }
                }
            }
            let chroma = |kr: i32, kg: i32, kb: i32| ((kr * sr + kg * sg + kb * sb) / n + 128 * ONE + ONE / 2).clamp(0, 255 * ONE) >> 16;
            c[cx * 2] = chroma(CB_R, CB_G, CB_B) as u8;
            c[cx * 2 + 1] = chroma(CR_R, CR_G, CR_B) as u8;
        }
    });
    Some((y, cb_cr))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the GPU draws for one Y, Cb, Cr: `MATRIX` applied as the
    /// shader applies it, then stored as 8 bits.
    fn gpu(y: u8, cb: u8, cr: u8) -> [u8; 3] {
        let input = [y as f32 / 255.0, cb as f32 / 255.0, cr as f32 / 255.0, 1.0];
        let channel = |c: usize| ((0..4).map(|k| MATRIX[k][c] * input[k]).sum::<f32>().clamp(0.0, 1.0) * 255.0).round() as u8;
        [channel(0), channel(1), channel(2)]
    }

    fn bgra(w: usize, h: usize, px: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
        (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| px(x, y)).collect()
    }

    #[test]
    fn planes_are_packed_luma_and_one_chroma_pair_per_block() {
        for (w, h) in [(4, 2), (5, 3), (1, 1), (64, 36), (1921, 1081)] {
            let (y, cb_cr) = nv12_from_bgra(&vec![255; w * h * 4], w, h).unwrap();
            assert_eq!(y.len(), w * h, "{w}x{h}: luma, rows of {w} bytes without padding");
            assert_eq!(cb_cr.len(), w.div_ceil(2) * h.div_ceil(2) * 2, "{w}x{h}: chroma, rows of {} pairs", w.div_ceil(2));
        }
        assert!(nv12_from_bgra(&[255; 12], 2, 2).is_none(), "a buffer the wrong size is not a picture");
        assert!(nv12_from_bgra(&[], 0, 0).is_none());
    }

    #[test]
    fn each_pixel_has_its_luma_and_each_block_its_chroma_in_place() {
        // Columns 0 and 1 white, then black, in 6x4: the luma rows follow
        // the pixels, and chroma pair (cx, cy) is block (cx, cy).
        let pic = bgra(6, 4, |x, y| if x < 2 && y < 2 { [255, 255, 255, 255] } else if x >= 4 { [255, 0, 0, 255] } else { [0, 0, 0, 255] });
        let (y, cb_cr) = nv12_from_bgra(&pic, 6, 4).unwrap();
        assert_eq!(&y[..6], &[255, 255, 0, 0, 18, 18], "row 0: white, white, black, black, blue, blue");
        assert_eq!(&y[12..18], &[0, 0, 0, 0, 18, 18], "row 2");
        // Grey blocks have no colour; the blue block's Cb is highest.
        assert_eq!(&cb_cr[..4], &[128, 128, 128, 128]);
        assert_eq!(&cb_cr[4..6], &[255, 116], "block 2: blue");
        assert_eq!(&cb_cr[6..8], &[128, 128], "block 3, second chroma row, starts at 3 pairs in");
    }

    #[test]
    fn an_odd_edge_takes_the_pixels_it_has() {
        // 3x1: the last block holds one pixel, red, so its chroma is red's.
        let pic = bgra(3, 1, |x, _| if x == 2 { [0, 0, 255, 255] } else { [0, 0, 0, 255] });
        let (_, cb_cr) = nv12_from_bgra(&pic, 3, 1).unwrap();
        let back = gpu(54, cb_cr[2], cb_cr[3]);
        assert!(back[0] > 250 && back[1] < 5 && back[2] < 5, "red: {back:?}");
    }

    #[test]
    fn the_matrix_gives_back_the_colours_converted() {
        for &[b, g, r] in &[[0, 0, 0], [255, 255, 255], [0, 0, 255], [0, 255, 0], [255, 0, 0], [40, 200, 90], [128, 128, 128], [10, 20, 250]] {
            let pic = bgra(2, 2, |_, _| [b, g, r, 255]);
            let (y, c) = nv12_from_bgra(&pic, 2, 2).unwrap();
            assert!(y.iter().all(|&v| v == y[0]));
            let back = gpu(y[0], c[0], c[1]);
            for (got, want) in back.iter().zip([r, g, b]) {
                assert!(got.abs_diff(want) <= 2, "{r},{g},{b} came back as {back:?}");
            }
        }
        assert_eq!([MATRIX[0][3], MATRIX[1][3], MATRIX[2][3], MATRIX[3][3]], [0.0, 0.0, 0.0, 1.0], "opaque, with no alpha from colour");
    }

    #[test]
    fn a_picture_with_any_pixel_not_opaque_is_not_made_into_planes() {
        let mut pic = vec![255u8; 64 * 36 * 4];
        assert!(opaque(&pic));
        pic[64 * 36 * 4 - 1] = 254;
        assert!(!opaque(&pic));
        assert!(nv12_from_bgra(&pic, 64, 36).is_none());
    }
}
