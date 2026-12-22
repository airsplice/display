//! What is kept between launches: which source each display shows, where
//! the sound comes from, the audio device, and the outputs' switch.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    /// Display (by its stable id) to source (by `SourceId`).
    pub routes: BTreeMap<String, String>,
    /// The source whose sound plays; `None` for none.
    pub sound: Option<String>,
    /// Stable id of the audio device; `None` for the system default.
    pub audio_device: Option<String>,
    pub outputs_on: bool,
    /// The show file last opened or saved.
    pub file: Option<PathBuf>,
}

impl Default for Session {
    fn default() -> Self {
        Session { routes: BTreeMap::new(), sound: None, audio_device: None, outputs_on: true, file: None }
    }
}

impl Session {
    /// Sources saved by their names before the player and graphics
    /// spelled themselves "Airsplice": they still show where they did.
    fn upgrade(&mut self) {
        fn respell(id: &mut String) {
            for (old, new) in [("AirSplice Player", "Airsplice Player"), ("AirSplice Graphics", "Airsplice Graphics")] {
                if id.contains(old) {
                    *id = id.replace(old, new);
                }
            }
        }
        self.routes.values_mut().for_each(respell);
        if let Some(sound) = &mut self.sound {
            respell(sound);
        }
    }
}

/// Where the session is kept.
pub struct Store(PathBuf);

impl Store {
    pub fn new(path: PathBuf) -> Store {
        Store(path)
    }

    /// In the platform's config folder.
    pub fn default_location() -> Option<Store> {
        dirs::config_dir().map(|d| Store(d.join("airsplice-display").join("session.json")))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// The saved session, or the default if there is none (or it cannot be
    /// read).
    pub fn load(&self) -> Session {
        let mut s: Session = std::fs::read(&self.0).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        s.upgrade();
        s
    }

    /// Save, through a temporary file, so a crash never leaves half a file.
    pub fn save(&self, s: &Session) -> std::io::Result<()> {
        if let Some(dir) = self.0.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.0.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(s)?)?;
        std::fs::rename(tmp, &self.0)
    }
}

/// Writes the session on a thread of its own, so the UI thread never waits
/// on the disk. Sessions handed over while one is being written are
/// folded: only the newest of them is written, and the file is always
/// replaced whole.
pub struct Writer {
    tx: Option<std::sync::mpsc::Sender<Session>>,
    /// Handed over and not yet written.
    pending: Arc<AtomicUsize>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    pub fn start(store: Store) -> Writer {
        let (tx, rx) = std::sync::mpsc::channel::<Session>();
        let pending = Arc::new(AtomicUsize::new(0));
        let count = pending.clone();
        let thread = std::thread::Builder::new()
            .name("session-write".into())
            .spawn(move || {
                while let Ok(mut now) = rx.recv() {
                    let mut taken = 1;
                    while let Ok(newer) = rx.try_recv() {
                        now = newer;
                        taken += 1;
                    }
                    if let Err(e) = store.save(&now) {
                        log::warn!("saving the session: {e}");
                    }
                    count.fetch_sub(taken, Ordering::AcqRel);
                }
            })
            .ok();
        Writer { tx: Some(tx), pending, thread }
    }

    /// Have `session` written, soon. Returns at once.
    pub fn write(&self, session: Session) {
        self.pending.fetch_add(1, Ordering::AcqRel);
        if self.tx.as_ref().is_none_or(|tx| tx.send(session).is_err()) {
            self.pending.fetch_sub(1, Ordering::AcqRel);
        }
    }

    /// What is handed over and not yet written, for quitting to wait on.
    pub fn pending(&self) -> Arc<AtomicUsize> {
        self.pending.clone()
    }

    /// Wait until everything handed over is written (tests, and nothing on
    /// the UI thread).
    pub fn flush(&self) {
        while self.pending.load(Ordering::Acquire) > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_round_trips_and_a_missing_one_is_the_default() {
        let dir = std::env::temp_dir().join(format!("airsplice-display-session-{}", std::process::id()));
        let store = Store::new(dir.join("session.json"));
        assert_eq!(store.load(), Session::default());
        let mut s = Session::default();
        s.routes.insert("display-1".into(), "omt:MAC (Show)".into());
        s.sound = Some("omt:MAC (Show)".into());
        s.outputs_on = false;
        store.save(&s).unwrap();
        assert_eq!(store.load(), s);
        assert!(!store.path().with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sources_saved_under_the_old_spelling_are_found_under_the_new() {
        let dir = std::env::temp_dir().join(format!("airsplice-display-respell-{}", std::process::id()));
        let store = Store::new(dir.join("session.json"));
        std::fs::create_dir_all(&dir).unwrap();
        let old = r#"{"routes":{"d1":"omt:MAC (AirSplice Player)","d2":"syphon:AirSplice Graphics","d3":"omt:MAC (Show)"},"sound":"syphon:AirSplice Player","outputs_on":true}"#;
        std::fs::write(store.path(), old).unwrap();
        let s = store.load();
        assert_eq!(s.routes["d1"], "omt:MAC (Airsplice Player)");
        assert_eq!(s.routes["d2"], "syphon:Airsplice Graphics");
        assert_eq!(s.routes["d3"], "omt:MAC (Show)");
        assert_eq!(s.sound.as_deref(), Some("syphon:Airsplice Player"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_writer_writes_the_newest_session_off_the_callers_thread() {
        let dir = std::env::temp_dir().join(format!("airsplice-display-writer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.join("nested").join("session.json"));
        let writer = Writer::start(Store::new(store.path().to_path_buf()));
        for n in 0..50 {
            let mut s = Session::default();
            s.routes.insert("display".into(), format!("omt:Source {n}"));
            writer.write(s);
        }
        writer.flush();
        assert_eq!(store.load().routes.get("display").map(String::as_str), Some("omt:Source 49"));
        drop(writer);
        let _ = std::fs::remove_dir_all(dir);
    }
}
