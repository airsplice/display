//! What is kept between launches: which source each display shows and how
//! its picture is placed there, where the sound comes from, the audio device, and the outputs' switch.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::JoinHandle;

use airsplice_file::store::{Loaded, Store};
use serde::{Deserialize, Serialize};

use crate::adjust::Adjust;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    /// Display (by its stable id) to source (by `SourceId`).
    pub routes: BTreeMap<String, String>,
    /// Display (by its stable id) to how its picture is placed on it,
    /// for those not as they come.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub adjust: BTreeMap<String, Adjust>,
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
        Session { routes: BTreeMap::new(), adjust: BTreeMap::new(), sound: None, audio_device: None, outputs_on: true, file: None }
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

/// The version of the session file this build writes. Adding an optional
/// key does not change it.
const VERSION: u64 = 1;

/// What the operator is told the file is, when it is set aside.
const WHAT: &str = "The session kept from last time";

/// Where the session is kept: one file in the shared crate's store, which
/// names its version, replaces it whole, and sets aside one it cannot use.
pub struct Kept(Store);

impl Kept {
    pub fn new(path: PathBuf) -> Kept {
        Kept(Store::new(path, VERSION))
    }

    /// In the platform's config folder.
    pub fn default_location() -> Option<Kept> {
        airsplice_file::store::config_dir(dirs::config_dir()).map(|d| Kept::new(d.join("airsplice-display").join("session.json")))
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// The saved session, or the default if there is none. A file that
    /// cannot be read, or that a newer version wrote, is set aside and not
    /// used: the default then, with what to tell the operator.
    pub fn load(&self) -> (Session, Option<String>) {
        let (mut s, notice) = match self.0.load::<Session>() {
            Loaded::Read(s) => (s, None),
            Loaded::Missing => (Session::default(), None),
            Loaded::SetAside(aside) => {
                let notice = aside.notice(WHAT);
                log::warn!("{notice}");
                (Session::default(), Some(notice))
            }
        };
        s.upgrade();
        (s, notice)
    }

    /// Save, replacing the file whole. Refused while a file that could not
    /// be read is still in its place.
    pub fn save(&self, s: &Session) -> std::io::Result<()> {
        self.0.save(s)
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
    pub fn start(store: Kept) -> Writer {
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

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("airsplice-display-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_session_round_trips_and_a_missing_one_is_the_default() {
        let dir = folder("session");
        let store = Kept::new(dir.join("session.json"));
        assert_eq!(store.load(), (Session::default(), None));
        let mut s = Session::default();
        s.routes.insert("display-1".into(), "omt:MAC (Show)".into());
        s.adjust.insert("display-1".into(), Adjust { mirror: true, zoom: 1.5, ..Adjust::default() });
        s.sound = Some("omt:MAC (Show)".into());
        s.outputs_on = false;
        store.save(&s).unwrap();
        assert_eq!(store.load(), (s, None));
        // The file names its version, and no temporary file is left.
        assert!(std::fs::read_to_string(store.path()).unwrap().starts_with("{\n  \"version\": 1,\n  \"routes\": {"));
        assert_eq!(names(&dir), ["session.json"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_session_written_before_the_file_had_a_version_still_opens() {
        let dir = folder("unversioned");
        let store = Kept::new(dir.join("session.json"));
        std::fs::create_dir_all(&dir).unwrap();
        // As 0.2.0 wrote it: every key, pretty-printed, and no version.
        let old = "{\n  \"routes\": {\n    \"display-1\": \"omt:MAC (Show)\"\n  },\n  \"sound\": \"omt:MAC (Show)\",\n  \"audio_device\": null,\n  \"outputs_on\": false,\n  \"file\": \"/shows/Gig.airsplice\"\n}";
        std::fs::write(store.path(), old).unwrap();
        let (s, notice) = store.load();
        assert_eq!(notice, None);
        let expected = Session { routes: BTreeMap::from([("display-1".to_string(), "omt:MAC (Show)".to_string())]), adjust: BTreeMap::new(), sound: Some("omt:MAC (Show)".into()), audio_device: None, outputs_on: false, file: Some("/shows/Gig.airsplice".into()) };
        assert_eq!(s, expected);
        // It is left where it is, and the next save gives it its version.
        assert_eq!(names(&dir), ["session.json"]);
        assert_eq!(std::fs::read_to_string(store.path()).unwrap(), old);
        store.save(&s).unwrap();
        assert_eq!(std::fs::read_to_string(store.path()).unwrap(), old.replacen("{\n", "{\n  \"version\": 1,\n", 1));
        assert_eq!(store.load(), (expected, None));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_session_that_cannot_be_read_is_set_aside_and_not_written_over() {
        let dir = folder("unreadable");
        let store = Kept::new(dir.join("session.json"));
        std::fs::create_dir_all(&dir).unwrap();
        let half = "{\n  \"routes\": {\n    \"display-1\": \"omt:MAC (Sh";
        std::fs::write(store.path(), half).unwrap();
        let (s, notice) = store.load();
        assert_eq!(s, Session::default());
        let notice = notice.expect("the operator is told");
        assert!(notice.starts_with("The session kept from last time was not opened (") && notice.ends_with("; it is set aside as session.rejected.json"), "{notice}");
        assert_eq!(names(&dir), ["session.rejected.json"]);
        // What is chosen from here on is kept, and the file set aside is
        // as it was.
        let mut chosen = Session::default();
        chosen.routes.insert("display-1".into(), "omt:MAC (Other)".into());
        store.save(&chosen).unwrap();
        assert_eq!(store.load(), (chosen, None));
        assert_eq!(std::fs::read_to_string(dir.join("session.rejected.json")).unwrap(), half);
        // Valid JSON that is not a session is no more usable.
        std::fs::write(store.path(), r#"{"routes": 7}"#).unwrap();
        let (s, notice) = store.load();
        assert_eq!(s, Session::default());
        assert!(notice.is_some_and(|n| n.ends_with("; it is set aside as session.rejected-2.json")));
        assert_eq!(names(&dir), ["session.rejected-2.json", "session.rejected.json"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_session_from_a_newer_version_is_set_aside_and_not_written_over() {
        let dir = folder("newer");
        let store = Kept::new(dir.join("session.json"));
        std::fs::create_dir_all(&dir).unwrap();
        // Every key is one this build knows: only the version says no.
        let newer = r#"{"version": 2, "routes": {"display-1": "omt:MAC (Show)"}, "outputs_on": false}"#;
        std::fs::write(store.path(), newer).unwrap();
        let (s, notice) = store.load();
        assert_eq!(s, Session::default());
        assert_eq!(notice.as_deref(), Some("The session kept from last time was not opened (it was written by a newer version of this app (version 2; this reads up to 1)); it is set aside as session.rejected.json"));
        store.save(&Session::default()).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("session.rejected.json")).unwrap(), newer);
        assert_eq!(names(&dir), ["session.json", "session.rejected.json"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_session_that_cannot_be_set_aside_is_left_alone_by_the_writer() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("stuck");
        let store = Kept::new(dir.join("session.json"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(store.path(), "not a session").unwrap();
        // Nothing in the folder can be renamed.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let (_, notice) = store.load();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Root renames regardless: then there is nothing to check here.
        if names(&dir) == ["session.json"] {
            assert!(notice.is_some_and(|n| n.ends_with("it could not be set aside, so nothing will be kept until it is moved")));
            let path = store.path().to_path_buf();
            let writer = Writer::start(store);
            writer.write(Session { outputs_on: false, ..Session::default() });
            writer.flush();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "not a session");
            // Once it is out of the way, the writer keeps the session.
            std::fs::rename(&path, dir.join("mine.json")).unwrap();
            writer.write(Session { outputs_on: false, ..Session::default() });
            writer.flush();
            assert!(!Kept::new(path).load().0.outputs_on);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sources_saved_under_the_old_spelling_are_found_under_the_new() {
        let dir = folder("respell");
        let store = Kept::new(dir.join("session.json"));
        std::fs::create_dir_all(&dir).unwrap();
        let old = r#"{"routes":{"d1":"omt:MAC (AirSplice Player)","d2":"syphon:AirSplice Graphics","d3":"omt:MAC (Show)"},"sound":"syphon:AirSplice Player","outputs_on":true}"#;
        std::fs::write(store.path(), old).unwrap();
        let (s, notice) = store.load();
        assert_eq!(notice, None);
        assert_eq!(s.routes["d1"], "omt:MAC (Airsplice Player)");
        assert_eq!(s.routes["d2"], "syphon:Airsplice Graphics");
        assert_eq!(s.routes["d3"], "omt:MAC (Show)");
        assert_eq!(s.sound.as_deref(), Some("syphon:Airsplice Player"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_writer_writes_the_newest_session_off_the_callers_thread() {
        let dir = folder("writer");
        let store = Kept::new(dir.join("nested").join("session.json"));
        let writer = Writer::start(Kept::new(store.path().to_path_buf()));
        for n in 0..50 {
            let mut s = Session::default();
            s.routes.insert("display".into(), format!("omt:Source {n}"));
            writer.write(s);
        }
        writer.flush();
        assert_eq!(store.load().0.routes.get("display").map(String::as_str), Some("omt:Source 49"));
        drop(writer);
        let _ = std::fs::remove_dir_all(dir);
    }
}
