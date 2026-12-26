//! Syphon sources: a client on airsplice-syphon.

use std::sync::Arc;

use super::{Feed, Shared};

/// Receive the server with `uuid`, if it is still there.
pub fn open(uuid: &str) -> Option<Feed> {
    let shared = Arc::new(Shared::default());
    let s = shared.clone();
    let client = airsplice_syphon::Client::connect(uuid, move |w, h, bgra| s.picture(w, h, bgra.to_vec()))
        .map_err(|e| log::warn!("Syphon: {e:#}"))
        .ok()?;
    Some(Feed::new(shared, Box::new(client)))
}
