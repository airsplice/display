//! Sources: what is being sent (over OMT, Syphon or Spout), and receiving
//! one. Knows nothing of windows.
//!
//! The [`Catalog`] lists the sources there are now, each with a stable
//! [`SourceId`] (its kind and name, so a route to it survives restarts and
//! the source going and coming back). A [`Feed`] receives one source: it
//! keeps the newest picture, numbered, for whoever shows it, and passes
//! sound (OMT's) to a [`crate::sound::Input`] when one is attached.

pub(crate) mod omt;
#[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
pub mod yuv;
#[cfg(target_os = "windows")]
mod spout;
#[cfg(target_os = "macos")]
mod syphon;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use gpui::RenderImage;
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

/// A received picture in the form GPUI draws it, made on the receiving
/// thread so the UI thread only swaps an `Arc`. Cloning shares it.
#[derive(Clone)]
pub enum Picture {
    /// BGRA, rows packed, in an image that owns the receiver's buffer:
    /// nothing is copied to make it.
    Image(Arc<RenderImage>),
    /// An opaque picture as 4:2:0 planes, which GPUI converts on the GPU
    /// into textures it reuses (see [`yuv`]). Linux and Windows only: on a Mac GPUI
    /// draws no such pictures.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
    Yuv(Arc<gpui::YuvImage>),
}

impl Picture {
    /// The picture for a BGRA buffer of `width` x `height`, rows packed: an
    /// image owning `bgra`. `None` if the buffer is the wrong size.
    pub fn from_bgra(width: u32, height: u32, bgra: Vec<u8>) -> Option<Picture> {
        // GPUI treats the buffer as BGRA, whatever the type's name.
        let buffer = image::RgbaImage::from_raw(width, height, bgra)?;
        Some(Picture::Image(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))))
    }

    /// The picture for planes as OMT's decoder left them: drawn from them
    /// on the GPU when opaque, else converted to a BGRA image, which
    /// carries the alpha. `None` if the planes are the wrong size.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
    pub fn from_planes(planes: airsplice_omt::vmx::Planes) -> Option<Picture> {
        let (width, height) = (planes.width as u32, planes.height as u32);
        if !yuv::opaque(&planes) {
            return Picture::from_bgra(width, height, airsplice_omt::vmx::bgra_from_planes(&planes));
        }
        let (y, cb_cr) = yuv::nv12_from_planes(planes)?;
        Some(Picture::Yuv(Arc::new(gpui::YuvImage::new(width, height, y, cb_cr, yuv::MATRIX))))
    }

    /// Whether both are the same picture.
    pub fn ptr_eq(&self, other: &Picture) -> bool {
        match (self, other) {
            (Picture::Image(a), Picture::Image(b)) => Arc::ptr_eq(a, b),
            #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
            (Picture::Yuv(a), Picture::Yuv(b)) => Arc::ptr_eq(a, b),
            #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
            _ => false,
        }
    }

    /// Width and height in pixels.
    pub fn size(&self) -> (u32, u32) {
        match self {
            Picture::Image(i) => {
                let s = i.size(0);
                (s.width.0 as u32, s.height.0 as u32)
            }
            #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
            Picture::Yuv(y) => (y.width(), y.height()),
        }
    }

    /// The image, if it is one.
    pub fn image(&self) -> Option<&Arc<RenderImage>> {
        match self {
            Picture::Image(i) => Some(i),
            #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
            Picture::Yuv(_) => None,
        }
    }
}

/// A picture as received and its number (one more for each new picture).
/// Cloning shares the picture.
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub picture: Picture,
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
    /// A new picture has arrived, as BGRA.
    pub fn picture(&self, width: u32, height: u32, bgra: Vec<u8>) {
        // On the receiving thread, so the UI thread only ever swaps an `Arc`.
        if let Some(picture) = Picture::from_bgra(width, height, bgra) {
            self.store(width, height, picture);
        }
    }

    /// A new picture has arrived, as OMT's decoder left it.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
    pub fn planes(&self, planes: airsplice_omt::vmx::Planes) {
        let (width, height) = (planes.width as u32, planes.height as u32);
        if let Some(picture) = Picture::from_planes(planes) {
            self.store(width, height, picture);
        }
    }

    fn store(&self, width: u32, height: u32, picture: Picture) {
        let mut latest = self.latest.lock().unwrap();
        let seq = latest.as_ref().map_or(1, |f| f.seq + 1);
        *latest = Some(Frame { width, height, picture, seq });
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

/// Receiving one source. Dropping it stops the receiver, which waits for
/// the receiver's threads (one may be inside a 2 s connect), so the wait is
/// done on a thread of its own: dropping a feed never blocks the caller.
pub struct Feed {
    shared: Arc<Shared>,
    receiver: Option<Box<dyn Send>>,
}

impl Drop for Feed {
    fn drop(&mut self) {
        if let Some(receiver) = self.receiver.take() {
            // If no thread can be had, the receiver is dropped here instead.
            let _ = std::thread::Builder::new().name("feed-close".into()).spawn(move || drop(receiver));
        }
    }
}

impl Feed {
    /// A feed whose pictures come from `shared` (the receiver holds
    /// `receiver` alive).
    pub fn new(shared: Arc<Shared>, receiver: Box<dyn Send>) -> Feed {
        Feed { shared, receiver: Some(receiver) }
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

    #[test]
    fn closing_a_feed_whose_receiver_is_stuck_does_not_block() {
        use std::sync::mpsc::channel;
        use std::time::{Duration, Instant};
        // A receiver whose drop waits, as a join on a thread inside a connect does.
        struct Stuck(std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>);
        impl Drop for Stuck {
            fn drop(&mut self) {
                let _ = self.0.recv();
                let _ = self.1.send(());
            }
        }
        let (release, held) = channel();
        let (done, finished) = channel();
        let feed = Feed::new(Arc::new(Shared::default()), Box::new(Stuck(held, done)));
        let at = Instant::now();
        drop(feed);
        assert!(at.elapsed() < Duration::from_millis(500), "dropping returned at once");
        assert!(finished.try_recv().is_err(), "the receiver is still stopping");
        release.send(()).unwrap();
        finished.recv_timeout(Duration::from_secs(5)).expect("the receiver was dropped in the end");
    }

    #[test]
    fn a_picture_with_alpha_is_made_into_an_image_without_copying_its_pixels() {
        let shared = Arc::new(Shared::default());
        let feed = Feed::new(shared.clone(), Box::new(()));
        // Alpha 7: a key, which only an image carries.
        let pixels = vec![7u8; 64 * 36 * 4];
        let at = pixels.as_ptr();
        shared.picture(64, 36, pixels);
        let f = feed.latest().unwrap();
        assert_eq!(f.picture.image().expect("an image").as_bytes(0).unwrap().as_ptr(), at, "the image owns the receiver's buffer");
        // Asking again hands out the same image, not a new one.
        assert!(f.picture.ptr_eq(&feed.latest().unwrap().picture));
        // A buffer of the wrong size is not a picture.
        shared.picture(64, 36, vec![0; 10]);
        assert_eq!(feed.latest().unwrap().seq, 1);
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "windows"))]
    #[test]
    fn opaque_planes_are_drawn_from_planes_and_planes_with_alpha_as_an_image() {
        use airsplice_omt::vmx::Planes;
        let shared = Arc::new(Shared::default());
        let feed = Feed::new(shared.clone(), Box::new(()));
        let planes = |a: Option<Vec<u8>>| Planes { width: 64, height: 35, y: vec![235; 64 * 35], cb: vec![128; 32 * 35], cr: vec![128; 32 * 35], a };
        shared.planes(planes(None));
        let f = feed.latest().unwrap();
        assert!(matches!(f.picture, Picture::Yuv(_)), "the GPU converts it");
        assert_eq!((f.picture.size(), f.seq), ((64, 35), 1));
        shared.planes(planes(Some(vec![255; 64 * 35])));
        assert!(matches!(feed.latest().unwrap().picture, Picture::Yuv(_)), "an alpha plane all opaque is no key");
        shared.planes(planes(Some(vec![128; 64 * 35])));
        let f = feed.latest().unwrap();
        let bgra = f.picture.image().expect("a key keeps its alpha as an image").as_bytes(0).unwrap();
        assert_eq!(&bgra[..4], &[255, 255, 255, 128], "white, half transparent");
        // Planes the wrong size are not a picture.
        shared.planes(Planes { cb: vec![], ..planes(None) });
        assert_eq!(feed.latest().unwrap().seq, 3);
    }

    #[test]
    fn a_bgra_picture_is_an_image() {
        let shared = Arc::new(Shared::default());
        let feed = Feed::new(shared.clone(), Box::new(()));
        shared.picture(63, 35, [0u8, 0, 255, 255].repeat(63 * 35));
        let f = feed.latest().unwrap();
        assert_eq!(f.picture.size(), (63, 35));
        assert!(f.picture.image().is_some(), "Syphon and Spout pictures are images, opaque or not");
    }
}
