//! Spout sources: a receiver on airsplice-spout, polled on its own thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use super::{Feed, Shared};

struct Poller {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Poller {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Receive the sender called `name`.
pub fn open(name: &str) -> Option<Feed> {
    let shared = Arc::new(Shared::default());
    let stop = Arc::new(AtomicBool::new(false));
    let (s, halt, name) = (shared.clone(), stop.clone(), name.to_string());
    // Direct3D objects stay on the thread that made them.
    let thread = std::thread::Builder::new()
        .name("spout-receive".into())
        .spawn(move || {
            let Ok(mut receiver) = airsplice_spout::Receiver::connect(&name) else { return };
            while !halt.load(Ordering::Relaxed) {
                match receiver.receive() {
                    Ok(Some((w, h, bgra))) => s.picture(w, h, bgra),
                    Ok(None) => std::thread::sleep(Duration::from_millis(4)),
                    Err(e) => {
                        log::warn!("Spout: {e}");
                        std::thread::sleep(Duration::from_millis(250));
                    }
                }
            }
        })
        .ok()?;
    Some(Feed::new(shared, Box::new(Poller { stop, thread: Some(thread) })))
}
