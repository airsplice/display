//! Sources: what is being sent (over OMT, Syphon or Spout), and receiving
//! one. Knows nothing of windows.
//!
//! The [`Catalog`] lists the sources there are now, each with a stable
//! [`SourceId`] (its kind and name, so a route to it survives restarts and
//! the source going and coming back). A [`Feed`] receives one source: it
//! keeps the newest picture, numbered, for whoever shows it, and passes
//! sound (OMT's) to a [`crate::sound::Input`] when one is attached.

pub(crate) mod omt;
#[cfg(target_os = "windows")]
mod spout;
#[cfg(target_os = "macos")]
mod syphon;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::sound;

/// A source by kind and name: `omt:HOST (Name)`, `syphon:App - Name`,
/// `spout:Name`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SourceId(pub String);

impl SourceId {
    pub fn new(kind: Kind, name: &str) -> SourceId {
        SourceId(format!("{}:{name}", kind.key()))
    }

    pub fn kind(&self) -> Option<Kind> {
        let key = self.0.split(':').next()?;
        Kind::ALL.into_iter().find(|k| k.key() == key)
    }

    /// The name, without the kind.
    pub fn name(&self) -> &str {
        self.0.split_once(':').map_or(&self.0, |(_, n)| n)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Omt,
    Syphon,
    Spout,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Omt, Kind::Syphon, Kind::Spout];

    fn key(self) -> &'static str {
        match self {
            Kind::Omt => "omt",
            Kind::Syphon => "syphon",
            Kind::Spout => "spout",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Omt => "OMT",
            Kind::Syphon => "Syphon",
            Kind::Spout => "Spout",
        }
    }

    /// Whether sources of this kind carry sound.
    pub fn has_sound(self) -> bool {
        self == Kind::Omt
    }
}

/// A picture as received: BGRA, rows packed, and its number (one more for
/// each new picture).
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<Vec<u8>>,
    pub seq: u64,
}

/// What a feed's receiver shares with the feed.
#[derive(Default)]
pub struct Shared {
    latest: Mutex<Option<Frame>>,
    connected: AtomicBool,
    sound: Mutex<Option<sound::Input>>,
}

impl Shared {
    /// A new picture has arrived.
    pub fn picture(&self, width: u32, height: u32, bgra: Vec<u8>) {
        let mut latest = self.latest.lock().unwrap();
        let seq = latest.as_ref().map_or(1, |f| f.seq + 1);
        *latest = Some(Frame { width, height, bgra: Arc::new(bgra), seq });
        self.connected.store(true, Ordering::Relaxed);
    }

    /// Sound has arrived: interleaved stereo at `rate`.
    pub fn sound(&self, rate: u32, stereo: &[f32]) {
        if let Some(input) = self.sound.lock().unwrap().as_ref() {
            input.push(rate, stereo);
        }
    }

    pub fn set_connected(&self, on: bool) {
        self.connected.store(on, Ordering::Relaxed);
    }
}

/// Receiving one source. Dropping it stops the receiver.
pub struct Feed {
    shared: Arc<Shared>,
    _receiver: Box<dyn Send>,
}

impl Feed {
    /// A feed whose pictures come from `shared` (the receiver holds
    /// `receiver` alive).
    pub fn new(shared: Arc<Shared>, receiver: Box<dyn Send>) -> Feed {
        Feed { shared, _receiver: receiver }
    }

    /// The newest picture, if any has arrived.
    pub fn latest(&self) -> Option<Frame> {
        self.shared.latest.lock().unwrap().clone()
    }

    pub fn connected(&self) -> bool {
        self.shared.connected.load(Ordering::Relaxed)
    }

    /// Send this source's sound to `input` (or nowhere).
    pub fn set_sound(&self, input: Option<sound::Input>) {
        *self.shared.sound.lock().unwrap() = input;
    }
}

/// A source the catalog lists.
#[derive(Clone, Debug, PartialEq)]
pub struct Listing {
    pub id: SourceId,
    pub kind: Kind,
    pub label: String,
}

/// Where sources are found: the network (OMT) and this computer (Syphon,
/// Spout). Tests use a fixed list and their own feeds.
pub enum Catalog {
    Live(Box<Live>),
    Fixed(Vec<Listing>, fn(&SourceId) -> Option<Feed>),
}

pub struct Live {
    omt: Option<airsplice_omt::Discovery>,
    #[cfg(target_os = "macos")]
    syphon: airsplice_syphon::Directory,
}

/// Syphon servers' labels and UUIDs. Servers that describe themselves
/// alike (two copies of an app) are numbered, so neither hides the other.
#[cfg(target_os = "macos")]
fn syphon_labels(dir: &airsplice_syphon::Directory) -> Vec<(String, String)> {
    let mut servers = dir.servers();
    servers.sort_by(|a, b| a.uuid.cmp(&b.uuid));
    number_alike(servers.into_iter().map(|d| (d.label(), d.uuid)).collect())
}

/// Number the second and later entries with the same label: "Name 2".
pub fn number_alike(entries: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut seen: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    entries
        .into_iter()
        .map(|(label, key)| {
            let n = seen.entry(label.clone()).and_modify(|n| *n += 1).or_insert(1);
            (if *n == 1 { label } else { format!("{label} {n}") }, key)
        })
        .collect()
}

impl Catalog {
    /// Start looking for sources.
    pub fn start() -> Catalog {
        let omt = airsplice_omt::Discovery::start().map_err(|e| log::warn!("OMT discovery: {e:#}")).ok();
        Catalog::Live(Box::new(Live {
            omt,
            #[cfg(target_os = "macos")]
            syphon: airsplice_syphon::Directory::start(),
        }))
    }

    /// The sources there are now, by kind then name.
    pub fn list(&self) -> Vec<Listing> {
        let mut out = match self {
            Catalog::Fixed(list, _) => list.clone(),
            Catalog::Live(live) => {
                let mut out: Vec<Listing> = Vec::new();
                if let Some(d) = &live.omt {
                    out.extend(d.sources().into_iter().map(|s| Listing { id: SourceId::new(Kind::Omt, &s.name), kind: Kind::Omt, label: s.name }));
                }
                #[cfg(target_os = "macos")]
                out.extend(syphon_labels(&live.syphon).into_iter().map(|(label, _)| Listing { id: SourceId::new(Kind::Syphon, &label), kind: Kind::Syphon, label }));
                #[cfg(target_os = "windows")]
                out.extend(airsplice_spout::senders().into_iter().map(|n| Listing { id: SourceId::new(Kind::Spout, &n), kind: Kind::Spout, label: n }));
                out
            }
        };
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out.dedup_by(|a, b| a.id == b.id);
        out
    }

    /// Start receiving `id`, if it is there now.
    pub fn open(&self, id: &SourceId, sound: bool) -> Option<Feed> {
        match self {
            Catalog::Fixed(_, open) => open(id),
            Catalog::Live(live) => match id.kind()? {
                Kind::Omt => {
                    let source = live.omt.as_ref()?.sources().into_iter().find(|s| s.name == id.name())?;
                    Some(omt::open(&source, sound))
                }
                #[cfg(target_os = "macos")]
                Kind::Syphon => {
                    let (_, uuid) = syphon_labels(&live.syphon).into_iter().find(|(label, _)| label == id.name())?;
                    syphon::open(&uuid)
                }
                #[cfg(target_os = "windows")]
                Kind::Spout => spout::open(id.name()),
                #[allow(unreachable_patterns)]
                _ => None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_keep_the_kind_and_name() {
        let id = SourceId::new(Kind::Omt, "MAC (Airsplice Player)");
        assert_eq!(id.0, "omt:MAC (Airsplice Player)");
        assert_eq!((id.kind(), id.name()), (Some(Kind::Omt), "MAC (Airsplice Player)"));
        assert_eq!(SourceId("syphon:Mixer - Main: Out".into()).name(), "Mixer - Main: Out", "colons in names are kept");
        assert_eq!(SourceId("ndi:x".into()).kind(), None);
    }

    #[test]
    fn sources_that_describe_themselves_alike_are_numbered() {
        let e = |l: &str, k: &str| (l.to_string(), k.to_string());
        assert_eq!(
            number_alike(vec![e("Visuals", "a"), e("Visuals", "b"), e("Mixer", "c"), e("Visuals", "d")]),
            vec![e("Visuals", "a"), e("Visuals 2", "b"), e("Mixer", "c"), e("Visuals 3", "d")]
        );
    }

    #[test]
    fn a_feed_keeps_the_newest_picture_numbered() {
        let shared = Arc::new(Shared::default());
        let feed = Feed::new(shared.clone(), Box::new(()));
        assert!(feed.latest().is_none() && !feed.connected());
        shared.picture(2, 1, vec![0; 8]);
        shared.picture(4, 2, vec![1; 32]);
        let f = feed.latest().unwrap();
        assert_eq!((f.width, f.height, f.seq), (4, 2, 2));
        assert!(feed.connected());
    }
}
