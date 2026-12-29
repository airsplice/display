//! Drawing a received picture, and freeing what a window keeps for it.

use gpui::{AnyElement, IntoElement, ObjectFit, Styled, StyledImage, Window, canvas, img};

use crate::adjust::Adjust;
use crate::source::Picture;

/// The picture in its box, placed as `adjust` has it; as it comes, that is
/// filling the box with its shape kept. The box stands for the display:
/// what falls outside it is the business of whoever clips the box.
pub fn element(picture: &Picture, adjust: &Adjust) -> AnyElement {
    if !adjust.is_default() {
        return placed(picture.clone(), adjust.clone());
    }
    match picture {
        Picture::Image(image) => img(image.clone()).size_full().object_fit(ObjectFit::Contain).into_any_element(),
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
        Picture::Yuv(yuv) => gpui::surface(yuv.clone()).size_full().object_fit(ObjectFit::Contain).into_any_element(),
    }
}

/// The picture drawn onto the four points its corners land on.
fn placed(picture: Picture, adjust: Adjust) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let (width, height) = picture.size();
            let (size, display) = ((width as f32, height as f32), (f32::from(bounds.size.width), f32::from(bounds.size.height)));
            // Corners pulled into a shape no picture can take: drawn
            // without the pull, not left black.
            let square = || Adjust { corners: Default::default(), ..adjust.clone() }.warp(size, display);
            let Some(warp) = adjust.warp(size, display).or_else(square) else { return };
            let warp = warp.placed_at(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            let warp = gpui::Warp { u: warp.u, v: warp.v, w: warp.w };
            match &picture {
                Picture::Image(image) => {
                    if let Err(e) = window.paint_image_warped(bounds, image.clone(), 0, warp) {
                        log::warn!("drawing a picture: {e:#}");
                    }
                }
                #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
                Picture::Yuv(yuv) => window.paint_yuv_warped(bounds, yuv.clone(), warp),
            }
        },
    )
    .size_full()
    .into_any_element()
}

/// Free the copy `window` uploaded of an image no longer drawn there. A
/// picture drawn from planes needs nothing: GPUI frees its textures once it
/// is no longer drawn, and reuses them for the next picture of its size.
pub fn release(picture: Picture, window: &mut Window) {
    // A match, not an `if let`: on a Mac there is only the one kind.
    match picture {
        Picture::Image(image) => {
            let _ = window.drop_image(image);
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
        Picture::Yuv(_) => {}
    }
}
