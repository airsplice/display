//! Drawing a received picture, and freeing what a window keeps for it.

use gpui::{AnyElement, IntoElement, ObjectFit, Styled, StyledImage, Window, img};

use crate::source::Picture;

/// The picture filling its box, its shape kept.
pub fn element(picture: &Picture) -> AnyElement {
    match picture {
        Picture::Image(image) => img(image.clone()).size_full().object_fit(ObjectFit::Contain).into_any_element(),
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
        Picture::Yuv(yuv) => gpui::surface(yuv.clone()).size_full().object_fit(ObjectFit::Contain).into_any_element(),
    }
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
