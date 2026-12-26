//! OMT sources: a receiver on airsplice-omt.

use std::sync::Arc;

use super::{Feed, Shared};
use airsplice_omt::{Received, Receiver, Source};

/// Receive `source`, with its sound when `sound`.
pub fn open(source: &Source, sound: bool) -> Feed {
    let shared = Arc::new(Shared::default());
    let s = shared.clone();
    let receiver = Receiver::connect(source.sockets(), sound, move |r| match r {
        Received::Picture { width, height, bgra, .. } => s.picture(width as u32, height as u32, bgra),
        Received::Sound { rate, stereo, .. } => s.sound(rate, &stereo),
        Received::Connected(on) => s.set_connected(on),
    });
    Feed::new(shared, Box::new(receiver))
}
