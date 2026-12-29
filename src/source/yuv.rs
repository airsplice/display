//! OMT pictures as 4:2:0 planes, for GPUI to convert to RGB on the GPU.
//!
//! On Linux and Windows, airsplice-common's GPUI draws a `YuvImage` (a luma plane and
//! an interleaved chroma plane) into textures it keeps and reuses while
//! the pictures keep their size, at 1.5 bytes a pixel. An image is uploaded
//! as BGRA, 4 bytes a pixel, into a new texture each time. So the OMT
//! receiver hands over the planes it decoded (4:2:2, BT.709 at limited
//! range), and the receiving thread halves their chroma vertically: the
//! luma is used as it is, and the UI thread still only swaps an `Arc`.
//! `YuvImage` has no alpha: a picture with any pixel not opaque (graphics
//! with a key) is made into BGRA instead.

use airsplice_omt::vmx::Planes;

/// BT.709's weights of red and blue in luma.
const KR: f32 = 0.2126;
const KB: f32 = 0.0722;
const KG: f32 = 1.0 - KR - KB;

/// Four columns mapping (Y, Cb, Cr, 1), each read as 0 to 1, to
/// (R, G, B, 1) for BT.709 at limited range (luma 16 to 235, chroma 16 to
/// 240), as OMT's VMX codes pictures: what `gpui::YuvImage::new` takes.
pub const MATRIX: [[f32; 4]; 4] = {
    let ys = 255.0 / 219.0;
    let cs = 255.0 / 224.0;
    let rv = 2.0 * (1.0 - KR) * cs;
    let bu = 2.0 * (1.0 - KB) * cs;
    let gu = 2.0 * (1.0 - KB) * KB / KG * cs;
    let gv = 2.0 * (1.0 - KR) * KR / KG * cs;
    let (black, mid) = (16.0 / 255.0, 128.0 / 255.0);
    [[ys, ys, ys, 0.0], [0.0, -gu, bu, 0.0], [rv, -gv, 0.0, 0.0], [-ys * black - rv * mid, -ys * black + (gu + gv) * mid, -ys * black - bu * mid, 1.0]]
};

/// Whether every pixel is opaque: there is no alpha plane, or every value
/// in it is 255.
pub fn opaque(planes: &Planes) -> bool {
    planes.a.as_ref().is_none_or(|a| a.iter().all(|&v| v == 255))
}

/// The 4:2:2 planes as NV12: the luma plane as it is (moved, not copied),
/// then a Cb, Cr pair for each 2x2 block, the average of the two rows'
/// samples (a last odd row is taken alone). Rows of `width / 2` pairs,
/// `height.div_ceil(2)` rows. `None` if the planes are not the sizes
/// their width and height say.
pub fn nv12_from_planes(planes: Planes) -> Option<(Vec<u8>, Vec<u8>)> {
    let (w, h) = (planes.width, planes.height);
    let cw = w / 2;
    if w == 0 || h == 0 || w % 2 != 0 || planes.y.len() != w * h || planes.cb.len() != cw * h || planes.cr.len() != cw * h {
        return None;
    }
    let mut cb_cr = vec![0u8; cw * h.div_ceil(2) * 2];
    for (row, out) in cb_cr.chunks_exact_mut(cw * 2).enumerate() {
        let (a, b) = (row * 2 * cw, (row * 2 + 1).min(h - 1) * cw);
        for x in 0..cw {
            let avg = |p: &[u8]| (p[a + x] as u16 + p[b + x] as u16).div_ceil(2) as u8;
            out[x * 2] = avg(&planes.cb);
            out[x * 2 + 1] = avg(&planes.cr);
        }
    }
    Some((planes.y, cb_cr))
}

#[cfg(test)]
mod tests {
    use super::*;
    use airsplice_omt::vmx;

    /// What the GPU draws for one Y, Cb, Cr: `MATRIX` applied as the
    /// shader applies it, then stored as 8 bits.
    fn gpu(y: u8, cb: u8, cr: u8) -> [u8; 3] {
        let input = [y as f32 / 255.0, cb as f32 / 255.0, cr as f32 / 255.0, 1.0];
        let channel = |c: usize| ((0..4).map(|k| MATRIX[k][c] * input[k]).sum::<f32>().clamp(0.0, 1.0) * 255.0).round() as u8;
        [channel(0), channel(1), channel(2)]
    }

    fn planes(w: usize, h: usize, cb: impl Fn(usize, usize) -> u8, a: Option<Vec<u8>>) -> Planes {
        let cw = w / 2;
        Planes { width: w, height: h, y: (0..w * h).map(|i| (i % 220 + 16) as u8).collect(), cb: (0..cw * h).map(|i| cb(i % cw, i / cw)).collect(), cr: vec![128; cw * h], a }
    }

    #[test]
    fn luma_is_moved_and_chroma_is_one_pair_per_block() {
        for (w, h) in [(4, 2), (6, 3), (2, 1), (64, 36), (1920, 1081)] {
            let p = planes(w, h, |_, _| 128, None);
            let at = p.y.as_ptr();
            let (y, cb_cr) = nv12_from_planes(p).unwrap();
            assert_eq!(y.as_ptr(), at, "{w}x{h}: the decoder's luma, not a copy");
            assert_eq!(y.len(), w * h, "{w}x{h}: luma, rows of {w} bytes without padding");
            assert_eq!(cb_cr.len(), (w / 2) * h.div_ceil(2) * 2, "{w}x{h}: chroma, rows of {} pairs", w / 2);
        }
        let mut short = planes(4, 2, |_, _| 128, None);
        short.cb.pop();
        assert!(nv12_from_planes(short).is_none(), "planes the wrong size are not a picture");
    }

    #[test]
    fn each_chroma_pair_averages_the_two_rows_of_its_block() {
        // Cb is 10 times the column plus the row: 6x3, three 4:2:2 rows.
        let (_, cb_cr) = nv12_from_planes(planes(6, 3, |x, y| (10 * x + y) as u8 + 100, None)).unwrap();
        // Rows 0 and 1 averaged (100.5 rounds up), Cr as it was.
        assert_eq!(&cb_cr[..6], &[101, 128, 111, 128, 121, 128]);
        // The odd last row alone, starting 3 pairs in.
        assert_eq!(&cb_cr[6..], &[102, 128, 112, 128, 122, 128]);
    }

    #[test]
    fn the_matrix_draws_what_the_cpu_conversion_draws() {
        for y in (16..=235).step_by(9) {
            for cb in (16..=240).step_by(16) {
                for cr in (16..=240).step_by(16) {
                    let p = Planes { width: 2, height: 1, y: vec![y as u8; 2], cb: vec![cb as u8], cr: vec![cr as u8], a: None };
                    let cpu = vmx::bgra_from_planes(&p);
                    let got = gpu(y as u8, cb as u8, cr as u8);
                    for (g, c) in got.iter().zip([cpu[2], cpu[1], cpu[0]]) {
                        assert!(g.abs_diff(c) <= 2, "{y},{cb},{cr}: gpu {got:?}, cpu bgra {:?}", &cpu[..4]);
                    }
                }
            }
        }
        assert_eq!(gpu(16, 128, 128), [0, 0, 0], "limited range black");
        assert_eq!(gpu(235, 128, 128), [255, 255, 255], "limited range white");
        assert_eq!([MATRIX[0][3], MATRIX[1][3], MATRIX[2][3], MATRIX[3][3]], [0.0, 0.0, 0.0, 1.0], "opaque, with no alpha from colour");
    }

    #[test]
    fn a_picture_is_opaque_without_an_alpha_plane_or_with_one_all_255() {
        assert!(opaque(&planes(4, 2, |_, _| 128, None)));
        assert!(opaque(&planes(4, 2, |_, _| 128, Some(vec![255; 8]))));
        let mut a = vec![255; 8];
        a[7] = 254;
        assert!(!opaque(&planes(4, 2, |_, _| 128, Some(a))));
    }
}
