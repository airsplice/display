//! OMT sources: a receiver on airsplice-omt.

use std::sync::Arc;

use super::{Feed, Shared};
use airsplice_omt::{Received, Receiver, Source};

/// Receive `source`, with its sound when `sound`.
pub fn open(source: &Source, sound: bool) -> Feed {
    let shared = Arc::new(Shared::default());
    let s = shared.clone();
    // On Linux and Windows the pictures come as the planes they were decoded to, which
    // GPUI draws as they are; elsewhere as BGRA, which it draws as images.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
    let connect = Receiver::connect_planes;
    #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "windows")))]
    let connect = Receiver::connect;
    let receiver = connect(source.sockets(), sound, move |r| match r {
        Received::Picture { width, height, bgra, .. } => s.picture(width as u32, height as u32, bgra),
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
        Received::Planes { planes, .. } => s.planes(planes),
        #[cfg(not(any(target_os = "linux", target_os = "freebsd", target_os = "windows")))]
        Received::Planes { .. } => {}
        Received::Sound { rate, stereo, .. } => s.sound(rate, &stereo),
        Received::Connected(on) => s.set_connected(on),
    });
    Feed::new(shared, Box::new(receiver))
}
