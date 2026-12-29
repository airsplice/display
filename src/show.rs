//! Shows in `.airsplice` files, the YAML documents Airsplice tools share:
//! which source each monitor shows, the sound and the outputs' switch are
//! the `display` section, with its own version. The same file can hold the
//! other tools' sections (a whole show in one file); they, and keys this
//! version does not know, are kept when the file is written back.
//!
//! A monitor is written with how it is listed ("Main display", "Display
//! 2") and its stable id on the computer that saved it. Opened, it is
//! found by that id, else by how it is listed, so a show moves to another
//! computer with its monitors in the same order. The audio device is this
//! computer's, and stays in the session.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use serde_norway::{Mapping, Value};

use crate::adjust::Adjust;

/// The file extension.
pub const EXTENSION: &str = airsplice_file::EXTENSION;
/// How long a save waits for another tool that is saving the same file.
pub const LOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// The show's section.
pub const SECTION: &str = "display";
/// The newest version of the section this reads, and the one it writes.
/// It changes only when an existing key changes meaning or shape.
pub const SECTION_VERSION: u64 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Show {
    #[serde(default = "on")]
    pub outputs_on: bool,
    /// The source whose sound plays (a source id, `omt:NAME`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub monitors: Vec<Monitor>,
    /// Keys this version does not know, kept.
    #[serde(flatten)]
    pub other: BTreeMap<String, serde_json::Value>,
}

/// A monitor and the source it shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Monitor {
    /// How it is listed: "Main display", "Display 2".
    pub display: String,
    /// Its stable id on the computer that saved the show.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub source: String,
    /// How the picture is placed on it; left out when as it comes.
    #[serde(default, skip_serializing_if = "Adjust::is_default")]
    pub adjust: Adjust,
    #[serde(flatten)]
    pub other: BTreeMap<String, serde_json::Value>,
}

fn on() -> bool {
    true
}

impl Default for Show {
    fn default() -> Self {
        Show { outputs_on: true, sound: None, monitors: Vec::new(), other: BTreeMap::new() }
    }
}

impl Show {
    /// Routes for the monitors connected, `(id, label)` each: each
    /// monitor in the show found by its id, else by how it is listed.
    /// Also how many in the show are not connected.
    pub fn routes(&self, connected: &[(String, String)]) -> (BTreeMap<String, String>, usize) {
        let found = self.found(connected);
        let routes = self.monitors.iter().zip(&found).filter_map(|(m, id)| Some((id.clone()?, m.source.clone()))).collect();
        (routes, found.iter().filter(|f| f.is_none()).count())
    }

    /// How the picture is placed on each connected monitor the show
    /// names, by the monitor's id here.
    pub fn adjusts(&self, connected: &[(String, String)]) -> BTreeMap<String, Adjust> {
        let found = self.found(connected);
        self.monitors.iter().zip(&found).filter_map(|(m, id)| Some((id.clone()?, m.adjust.clone().bounded()))).collect()
    }

    /// For each monitor in the show, the connected one it is: by id, else
    /// by how it is listed.
    fn found(&self, connected: &[(String, String)]) -> Vec<Option<String>> {
        let mut taken: Vec<String> = Vec::new();
        self.monitors
            .iter()
            .map(|m| {
                let by_id = connected.iter().find(|(id, _)| !m.id.is_empty() && *id == m.id);
                let by_label = || connected.iter().find(|(id, label)| *label == m.display && !taken.contains(id) && !self.monitors.iter().any(|o| o.id == *id));
                let id = by_id.or_else(by_label).map(|(id, _)| id.clone());
                taken.extend(id.clone());
                id
            })
            .collect()
    }

    /// The show `routes` (monitor id to source id) make, with each
    /// monitor as it is listed in `connected` and its picture placed as
    /// `adjust` has it. From `kept`, the show it
    /// was opened from: its monitors not connected here, as they were, and
    /// keys this version does not know.
    pub fn of(routes: &BTreeMap<String, String>, adjust: &BTreeMap<String, Adjust>, connected: &[(String, String)], sound: Option<String>, outputs_on: bool, kept: Option<&Show>) -> Show {
        let found = kept.map(|k| k.found(connected)).unwrap_or_default();
        let kept_as = |id: &str| kept.and_then(|k| k.monitors.iter().zip(&found).find(|(_, f)| f.as_deref() == Some(id)).map(|(m, _)| m.other.clone()));
        let mut monitors: Vec<Monitor> = connected
            .iter()
            .filter_map(|(id, label)| {
                let source = routes.get(id)?;
                Some(Monitor { display: label.clone(), id: id.clone(), source: source.clone(), adjust: adjust.get(id).cloned().unwrap_or_default(), other: kept_as(id).unwrap_or_default() })
            })
            .collect();
        if let Some(k) = kept {
            monitors.extend(k.monitors.iter().zip(&found).filter(|(_, f)| f.is_none()).map(|(m, _)| m.clone()));
        }
        Show { outputs_on, sound, monitors, other: kept.map(|k| k.other.clone()).unwrap_or_default() }
    }

    /// The show in the `.airsplice` file at `path`.
    pub fn load(path: &Path) -> Result<Show> {
        let name = file_name(path);
        // Only this section is read: see `airsplice_file::read_section`.
        let mut section = match airsplice_file::read_section(path, SECTION).with_context(|| name.clone())? {
            Some(Value::Mapping(map)) => map,
            Some(Value::Null) => Mapping::new(),
            Some(_) => bail!("{name}: {SECTION}: expected a mapping"),
            None => bail!("{name} has no monitors in it"),
        };
        // The version first: a newer show is reported as newer, not as
        // whatever its new shape fails on.
        airsplice_file::take_section_version(SECTION, &mut section, SECTION_VERSION).with_context(|| name.clone())?;
        let json = serde_json::to_value(Value::Mapping(section))?;
        serde_json::from_value(json).with_context(|| format!("{name}: {SECTION}"))
    }

    /// Write the show into the `.airsplice` file at `path`, atomically.
    /// Over an existing file, every other section stays as it was; a file
    /// that cannot be read is left alone rather than lose what is in it.
    /// Waits for the lock and writes on this thread; the window uses
    /// [`Show::save_async`] instead.
    pub fn save(&self, path: &Path) -> Result<()> {
        Self::make_folder(path)?;
        let lock = airsplice_file::Lock::take_within(path, LOCK_TIMEOUT).with_context(|| file_name(path))?;
        self.write_locked(path, lock)
    }

    /// [`Show::save`] for a background task: waits for the lock on
    /// `sleep` (the executor's timer) and for at most [`LOCK_TIMEOUT`], so
    /// another tool holding it fails the save instead of hanging it.
    pub async fn save_async<S, F>(&self, path: &Path, sleep: S) -> Result<()>
    where
        S: FnMut(std::time::Duration) -> F,
        F: std::future::Future<Output = ()>,
    {
        Self::make_folder(path)?;
        let lock = airsplice_file::Lock::take_within_async(path, LOCK_TIMEOUT, sleep).await.with_context(|| file_name(path))?;
        self.write_locked(path, lock)
    }

    fn make_folder(path: &Path) -> Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        Ok(())
    }

    /// Held from the read to the write: another tool saving at the same
    /// moment waits, and then reads what this one wrote.
    fn write_locked(&self, path: &Path, _lock: airsplice_file::Lock) -> Result<()> {
        let name = file_name(path);
        let text = serde_json::to_string(self)?;
        let Value::Mapping(section) = serde_norway::from_str(&text)? else { bail!("{name}: the show is not a mapping") };
        // The other sections are carried over as the text they are,
        // unread: a lighting show beside these monitors can be very large.
        let section = airsplice_file::with_section_version(SECTION_VERSION, section);
        airsplice_file::write_section(path, SECTION, &section).map_err(|e| match e {
            airsplice_file::Error::Io(_) | airsplice_file::Error::Busy => anyhow::Error::new(e).context(name.to_string()),
            e => anyhow::anyhow!("{name} is not readable as an airsplice file ({e}), so it was left alone"),
        })
    }
}

/// `path` with the extension, when it has none.
pub fn with_extension(path: &Path) -> std::path::PathBuf {
    if airsplice_file::is_airsplice_file(path) { path.to_path_buf() } else { path.with_extension(EXTENSION) }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(id: &str, label: &str) -> (String, String) {
        (id.into(), label.into())
    }

    #[test]
    fn monitors_are_found_by_id_then_by_how_they_are_listed() {
        let show = Show {
            monitors: vec![
                Monitor { display: "Main display".into(), id: "A".into(), source: "omt:X (Show)".into(), adjust: Adjust::default(), other: BTreeMap::new() },
                Monitor { display: "Display 2".into(), id: "B".into(), source: "syphon:Graphics".into(), adjust: Adjust::default(), other: BTreeMap::new() },
                Monitor { display: "Display 3".into(), id: "C".into(), source: "omt:Y".into(), adjust: Adjust::default(), other: BTreeMap::new() },
            ],
            ..Show::default()
        };
        // The same computer, the monitors reordered: by id.
        let (routes, missing) = show.routes(&[pair("B", "Main display"), pair("A", "Display 2"), pair("C", "Display 3")]);
        assert_eq!((routes["A"].as_str(), routes["B"].as_str(), missing), ("omt:X (Show)", "syphon:Graphics", 0));
        // Another computer, two monitors: by how they are listed; the
        // third is not there.
        let (routes, missing) = show.routes(&[pair("P", "Main display"), pair("Q", "Display 2")]);
        assert_eq!((routes["P"].as_str(), routes["Q"].as_str(), missing), ("omt:X (Show)", "syphon:Graphics", 1));
    }

    #[test]
    fn a_show_saves_and_opens_beside_other_tools_sections() {
        let dir = std::env::temp_dir().join(format!("airsplice-display-show-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("show.airsplice");
        std::fs::write(&path, "version: 1\nlighting:\n  version: 1\n  cues: []\ndisplay:\n  version: 1\n  monitors:\n  - display: Main display\n    id: A\n    source: omt:X (Show)\n    scale: fill\n  later: kept\n").unwrap();
        let show = Show::load(&path).unwrap();
        assert!(show.outputs_on, "on unless it says otherwise");
        let connected = [pair("A", "Main display"), pair("B", "Display 2")];
        let mut routes = show.routes(&connected).0;
        routes.insert("B".into(), "syphon:Graphics".into());
        let mut adjust = show.adjusts(&connected);
        assert!(adjust["A"].is_default());
        adjust.insert("B".into(), Adjust { mirror: true, zoom: 0.9, ..Adjust::default() });
        let next = Show::of(&routes, &adjust, &connected, Some("omt:X (Show)".into()), false, Some(&show));
        next.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("lighting:\n  version: 1\n  cues: []\n"), "the console's show stays:\n{text}");
        assert!(text.contains("display:\n  version: 1\n  outputs_on: false\n"), "{text}");
        assert!(text.contains("scale: fill") && text.contains("later: kept"), "keys this version does not know stay:\n{text}");
        assert!(text.contains("    source: syphon:Graphics\n    adjust:\n      mirror: true\n      zoom: 0.9"), "how a picture is placed is written with its monitor, and only where it is not as it comes:\n{text}");
        assert_eq!(text.matches("adjust:").count(), 1, "{text}");
        assert_eq!(Show::load(&path).unwrap(), next);
        // Newer, missing, and not an airsplice file.
        std::fs::write(&path, "version: 1\ndisplay:\n  version: 2\n").unwrap();
        assert!(format!("{:#}", Show::load(&path).unwrap_err()).contains("written for version 2"));
        std::fs::write(&path, "version: 1\nplayer: {}\n").unwrap();
        assert_eq!(Show::load(&path).unwrap_err().to_string(), "show.airsplice has no monitors in it");
        std::fs::write(&path, "not: [an, airsplice file").unwrap();
        assert!(next.save(&path).unwrap_err().to_string().contains("so it was left alone"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn opens_its_part_of_the_whole_show_and_keeps_the_rest() {
        // The whole show in airsplice-file's README, as every tool reads it.
        let readme = airsplice_file::README;
        let start = readme.find("```yaml\n").unwrap() + 8;
        let text = &readme[start..start + readme[start..].find("```").unwrap()];
        let dir = std::env::temp_dir().join(format!("airsplice-display-whole-show-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("show.airsplice");
        std::fs::write(&path, text).unwrap();
        let show = Show::load(&path).unwrap();
        assert_eq!(show.monitors[0].source, "syphon:Airsplice Graphics");
        show.save(&path).unwrap();
        let before = airsplice_file::Document::from_yaml(text).unwrap();
        let after = airsplice_file::Document::read(&path).unwrap();
        assert_eq!(after.player, before.player, "the player's playlist stays");
        for (k, v) in &before.other {
            if k.as_str() != Some(SECTION) {
                assert_eq!(after.other.get(k), Some(v), "{k:?} stays");
            }
        }
        let order: Vec<_> = after.other.keys().filter_map(|k| k.as_str()).collect();
        assert_eq!(order, ["graphics", "lighting", "display"], "in their places");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_documented_example_is_a_show() {
        let doc = include_str!("../docs/file-format.md");
        let start = doc.find("```yaml\n").unwrap() + 8;
        let text = &doc[start..start + doc[start..].find("```").unwrap()];
        let file = std::env::temp_dir().join(format!("airsplice-display-doc-{}.airsplice", std::process::id()));
        std::fs::write(&file, text).unwrap();
        let show = Show::load(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        assert_eq!((show.monitors.len(), show.sound.as_deref()), (2, Some("omt:STAGE-MAC (Airsplice Player)")));
        let turned = &show.monitors[1].adjust;
        assert_eq!((turned.rotate.degrees(), turned.mirror, turned.zoom, turned.corners[1]), (90, true, 0.95, [-0.02, 0.01]), "the example's adjustment is read");
        assert!(show.other.is_empty() && show.monitors.iter().all(|m| m.other.is_empty()), "every key documented");
    }
}
