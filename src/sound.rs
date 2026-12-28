//! Sound out: one source's sound on an audio device.
//!
//! Sound arrives in blocks from the network at the sender's rate. The
//! pushing side (the network thread) resamples it to the device's rate
//! (linear interpolation, enough for monitoring a feed) and writes it to a
//! single-producer single-consumer ring of samples. The device's callback
//! only reads the ring: it takes no lock and does no conversion, so the
//! network thread can never make it wait. It plays on the device's first
//! two channels. The queue is kept short: when it holds more than
//! [`MAX_QUEUE`] (the sender's clock running fast, or a stall catching up)
//! the callback skips the oldest sound, so it stays in step with the
//! picture. Until [`START`] is queued the device plays silence, which rides
//! out the network's jitter.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};

/// Queued before playing starts, and the most kept.
const START: Duration = Duration::from_millis(60);
const MAX_QUEUE: Duration = Duration::from_millis(250);
const NO_FLUSH: usize = usize::MAX;
/// The ring holds twice the most kept, so the callback's trimming, not a
/// full ring, is what bounds the delay.
const RING: Duration = Duration::from_millis(500);

/// The samples between the two sides, as f32 bits. `head` and `tail` only
/// grow (they are positions, not indexes) and are always even: the ring
/// carries whole stereo frames.
struct Ring {
    slots: Box<[AtomicU32]>,
    /// Read by the callback.
    head: AtomicUsize,
    /// Written by the pushing side.
    tail: AtomicUsize,
    /// The pushing side asks the callback to drop what is queued before this
    /// position (`NO_FLUSH` for no request). Sound written after it stays.
    flush_to: AtomicUsize,
}

/// The pushing half. Only one thread may use it at a time.
struct Producer(Arc<Ring>);

/// The callback's half.
struct Consumer(Arc<Ring>);

fn ring(frames: usize) -> (Producer, Consumer) {
    let slots = (0..frames.max(1) * 2).map(|_| AtomicU32::new(0)).collect();
    let r = Arc::new(Ring { slots, head: AtomicUsize::new(0), tail: AtomicUsize::new(0), flush_to: AtomicUsize::new(NO_FLUSH) });
    (Producer(r.clone()), Consumer(r))
}

impl Producer {
    /// Add interleaved stereo. What does not fit is dropped (the newest
    /// first, since the callback owns the oldest); returns how many samples.
    fn write(&mut self, stereo: &[f32]) -> usize {
        let r = &*self.0;
        let tail = r.tail.load(Ordering::Relaxed);
        let head = r.head.load(Ordering::Acquire);
        let free = r.slots.len() - (tail - head);
        let n = stereo.len().min(free) & !1;
        for (i, s) in stereo[..n].iter().enumerate() {
            r.slots[(tail + i) % r.slots.len()].store(s.to_bits(), Ordering::Relaxed);
        }
        r.tail.store(tail + n, Ordering::Release);
        stereo.len() - n
    }
}

impl Consumer {
    /// Whole frames waiting.
    fn frames(&self) -> usize {
        (self.0.tail.load(Ordering::Acquire) - self.0.head.load(Ordering::Relaxed)) / 2
    }

    /// Drop the oldest frames until at most `max` are left.
    fn trim(&mut self, max: usize) {
        let extra = self.frames().saturating_sub(max);
        self.skip(extra);
    }

    fn skip(&mut self, frames: usize) {
        let head = self.0.head.load(Ordering::Relaxed);
        self.0.head.store(head + frames * 2, Ordering::Release);
    }

    /// Move the next frame into `out`, if there is one.
    fn pop(&mut self, out: &mut Vec<f32>) -> bool {
        if self.frames() == 0 {
            return false;
        }
        let r = &*self.0;
        let head = r.head.load(Ordering::Relaxed);
        for i in 0..2 {
            out.push(f32::from_bits(r.slots[(head + i) % r.slots.len()].load(Ordering::Relaxed)));
        }
        r.head.store(head + 2, Ordering::Release);
        true
    }
}

/// Linear interpolation from a source's rate to the device's, carried
/// across blocks.
struct Resampler {
    rate: u32,
    out_rate: u32,
    /// Where the next output frame is, in input frames after `prev`.
    pos: f64,
    /// The last input frame of the block before.
    prev: Option<[f32; 2]>,
}

impl Resampler {
    fn new(out_rate: u32) -> Resampler {
        Resampler { rate: out_rate, out_rate, pos: 0.0, prev: None }
    }

    /// Append `stereo` (interleaved, at `rate`) to `out` at the device's
    /// rate. Returns true if `rate` is not the one before, so what was
    /// converted at the old rate is stale and conversion starts again.
    fn convert(&mut self, rate: u32, stereo: &[f32], out: &mut Vec<f32>) -> bool {
        let changed = rate != self.rate;
        if changed {
            self.rate = rate;
            self.pos = 0.0;
            self.prev = None;
        }
        let stereo = &stereo[..stereo.len() & !1];
        if rate == self.out_rate {
            out.extend_from_slice(stereo);
            return changed;
        }
        let step = rate as f64 / self.out_rate as f64;
        let off = usize::from(self.prev.is_some());
        let n = off + stereo.len() / 2;
        let frame = |i: usize| -> [f32; 2] {
            if i < off { self.prev.unwrap_or_default() } else { [stereo[(i - off) * 2], stereo[(i - off) * 2 + 1]] }
        };
        let mut pos = self.pos;
        while (pos as usize) + 1 < n {
            let i = pos as usize;
            let t = (pos - i as f64) as f32;
            let (a, b) = (frame(i), frame(i + 1));
            out.extend([a[0] * (1.0 - t) + b[0] * t, a[1] * (1.0 - t) + b[1] * t]);
            pos += step;
        }
        if n > 0 {
            self.prev = Some(frame(n - 1));
            self.pos = pos - (n - 1) as f64;
        }
        changed
    }
}

/// What the network thread holds.
struct Pusher {
    resampler: Resampler,
    producer: Producer,
    /// Reused between blocks.
    scratch: Vec<f32>,
}

impl Pusher {
    /// Add interleaved stereo at `rate`. Returns how many samples did not fit.
    fn push(&mut self, rate: u32, stereo: &[f32]) -> usize {
        if rate == 0 {
            return 0;
        }
        self.scratch.clear();
        if self.resampler.convert(rate, stereo, &mut self.scratch) {
            // Another rate: start again at it.
            let r = &*self.producer.0;
            r.flush_to.store(r.tail.load(Ordering::Relaxed), Ordering::Release);
        }
        self.producer.write(&self.scratch)
    }
}

/// What the device's callback holds.
struct Puller {
    ring: Consumer,
    /// The device's rate.
    out_rate: u32,
    playing: bool,
}

impl Puller {
    fn frames_of(&self, d: Duration) -> usize {
        (self.out_rate as f64 * d.as_secs_f64()) as usize
    }

    /// The next `frames` output frames, stereo.
    fn pull(&mut self, frames: usize, out: &mut Vec<f32>) {
        out.clear();
        let flush_to = self.ring.0.flush_to.swap(NO_FLUSH, Ordering::Acquire);
        if flush_to != NO_FLUSH {
            let head = self.ring.0.head.load(Ordering::Relaxed);
            self.ring.0.head.store(head.max(flush_to), Ordering::Release);
            self.playing = false;
        }
        self.ring.trim(self.frames_of(MAX_QUEUE));
        if !self.playing && self.ring.frames() >= self.frames_of(START) {
            self.playing = true;
        }
        for _ in 0..frames {
            if !self.playing || !self.ring.pop(out) {
                self.playing = false;
                out.extend([0.0, 0.0]);
            }
        }
    }
}

fn pipe(out_rate: u32) -> (Pusher, Puller) {
    let (producer, consumer) = ring((out_rate as f64 * RING.as_secs_f64()) as usize);
    (Pusher { resampler: Resampler::new(out_rate), producer, scratch: Vec::new() }, Puller { ring: consumer, out_rate, playing: false })
}

/// Where a source's sound goes. The lock is among pushing threads (an old
/// feed's and a new one's, for a moment); the device never takes it.
#[derive(Clone)]
pub struct Input(Arc<Mutex<Pusher>>);

impl Input {
    pub fn push(&self, rate: u32, stereo: &[f32]) {
        self.0.lock().unwrap().push(rate, stereo);
    }
}

/// What opens a device, called on the device's own thread: what must stay
/// alive on that thread while it plays (the cpal stream), and where the
/// sound goes. Tests give one that opens no device.
pub type Opener = fn(Option<&str>) -> Result<(Box<dyn std::any::Any>, Input)>;

/// How opening a device went, so far.
#[derive(Clone)]
pub enum Opening {
    Pending,
    Open(Input),
    Failed(String),
}

/// An audio device opened, and kept open, on a thread of its own. Opening
/// one can take a noticeable time and a cpal stream cannot be moved between
/// threads, so the UI thread only starts it and later asks how it went.
/// Dropping it closes the device on that thread too.
pub struct Sound {
    outcome: std::sync::mpsc::Receiver<std::result::Result<Input, String>>,
    state: Opening,
    /// Dropped with this: the device's thread then closes the device.
    _close: std::sync::mpsc::Sender<()>,
}

impl Sound {
    /// Start opening the device with stable id `device` (the system default
    /// when `None` or not connected) with `opener`. Returns at once.
    pub fn open(device: Option<String>, opener: Opener) -> Sound {
        let (tx, outcome) = std::sync::mpsc::channel();
        let (close, closed) = std::sync::mpsc::channel::<()>();
        let started = std::thread::Builder::new().name("sound-device".into()).spawn(move || match opener(device.as_deref()) {
            Ok((stream, input)) => {
                let _ = tx.send(Ok(input));
                // Until the `Sound` is dropped.
                let _ = closed.recv();
                drop(stream);
            }
            Err(e) => {
                let _ = tx.send(Err(format!("{e:#}")));
            }
        });
        let state = match started {
            Ok(_) => Opening::Pending,
            Err(e) => Opening::Failed(format!("starting the sound thread: {e}")),
        };
        Sound { outcome, state, _close: close }
    }

    /// How opening went: pending until the device's thread has said.
    pub fn poll(&mut self) -> Opening {
        if matches!(self.state, Opening::Pending) {
            match self.outcome.try_recv() {
                Ok(Ok(input)) => self.state = Opening::Open(input),
                Ok(Err(e)) => self.state = Opening::Failed(e),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.state = Opening::Failed("the sound thread stopped".into()),
            }
        }
        self.state.clone()
    }

    /// Still opening.
    pub fn pending(&self) -> bool {
        matches!(self.state, Opening::Pending)
    }
}

/// When to try opening a device again after it failed: soon at first, then
/// less often, up to [`Backoff::MAX`], so a device that keeps failing is
/// not opened again at every listing pass.
#[derive(Default)]
pub struct Backoff {
    failures: u32,
    next: Option<Instant>,
}

impl Backoff {
    const FIRST: Duration = Duration::from_millis(1500);
    const MAX: Duration = Duration::from_secs(30);

    /// Whether a try is allowed at `now`.
    pub fn due(&self, now: Instant) -> bool {
        self.next.is_none_or(|t| now >= t)
    }

    /// A try failed at `now`: the next one waits twice as long as the last.
    pub fn failed(&mut self, now: Instant) {
        let wait = Self::FIRST.saturating_mul(1 << self.failures.min(5)).min(Self::MAX);
        self.failures = self.failures.saturating_add(1);
        self.next = Some(now + wait);
    }

    /// Try at once next time: it worked, or the device or source changed.
    pub fn reset(&mut self) {
        *self = Backoff::default();
    }
}

/// An output device: its stable id and name.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

/// The output devices connected now.
pub fn devices() -> Vec<Device> {
    let Ok(list) = cpal::default_host().output_devices() else { return Vec::new() };
    let mut out: Vec<Device> = Vec::new();
    for d in list {
        let Ok(id) = d.id() else { continue };
        let name = d.description().map(|d| d.name().to_string()).unwrap_or_else(|_| id.id().to_string());
        let id = id.to_string();
        if !out.iter().any(|o| o.id == id) {
            out.push(Device { id, name });
        }
    }
    out
}

/// Open the device with stable id `device` (the system default when `None`
/// or not connected) and start it playing: the app's [`Opener`].
pub fn open_device(device: Option<&str>) -> Result<(Box<dyn std::any::Any>, Input)> {
    let host = cpal::default_host();
    let chosen = device.and_then(|want| host.output_devices().ok()?.find(|d| d.id().is_ok_and(|id| id.to_string() == want)));
    let device = match chosen {
        Some(d) => d,
        None => host.default_output_device().context("no audio output")?,
    };
    let supported = device.default_output_config().context("querying the audio output")?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let (pusher, puller) = pipe(config.sample_rate);
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, &config, puller),
        SampleFormat::I16 => build::<i16>(&device, &config, puller),
        SampleFormat::I32 => build::<i32>(&device, &config, puller),
        SampleFormat::U16 => build::<u16>(&device, &config, puller),
        other => Err(anyhow!("unsupported audio format {other:?}")),
    }?;
    stream.play().context("starting audio output")?;
    Ok((Box::new(stream), Input(Arc::new(Mutex::new(pusher)))))
}

impl Input {
    /// Where sound goes when no device plays it, for tests.
    #[cfg(test)]
    pub(crate) fn unplayed() -> Input {
        Input(Arc::new(Mutex::new(pipe(48_000).0)))
    }
}

fn build<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: &StreamConfig, mut puller: Puller) -> Result<Stream> {
    let channels = config.channels as usize;
    let mut stereo = Vec::new();
    Ok(device.build_output_stream(
        *config,
        move |out: &mut [T], _| {
            let frames = out.len() / channels.max(1);
            puller.pull(frames, &mut stereo);
            for (i, frame) in out.chunks_mut(channels.max(1)).enumerate() {
                for (c, slot) in frame.iter_mut().enumerate() {
                    // Left and right on the first two channels; silence on the
                    // rest; mono devices get the left.
                    let s = if c < 2 { stereo[i * 2 + c] } else { 0.0 };
                    *slot = T::from_sample(s);
                }
            }
        },
        |e| log::error!("audio stream error: {e}"),
        None,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_waits_for_a_little_then_plays_in_step() {
        let (mut tx, mut rx) = pipe(1000);
        let mut out = Vec::new();
        tx.push(1000, &[0.5; 40]); // 20 ms
        rx.pull(10, &mut out);
        assert!(out.iter().all(|&s| s == 0.0), "silence until 60 ms is queued");
        tx.push(1000, &[0.5; 120]);
        rx.pull(10, &mut out);
        assert!(out.iter().all(|&s| (s - 0.5).abs() < 1e-6), "then it plays");
    }

    #[test]
    fn another_rate_is_resampled_and_a_long_queue_is_trimmed() {
        let (mut tx, mut rx) = pipe(2000);
        let mut out = Vec::new();
        // A ramp at 1 kHz played at 2 kHz: twice the frames, in between.
        let ramp: Vec<f32> = (0..200).flat_map(|i| [i as f32, -(i as f32)]).collect();
        tx.push(1000, &ramp);
        rx.pull(4, &mut out);
        assert_eq!(out, vec![0.0, 0.0, 0.5, -0.5, 1.0, -1.0, 1.5, -1.5]);
        // A second of sound keeps only the last quarter.
        tx.push(1000, &[0.1; 2000]);
        rx.pull(0, &mut out);
        assert!(rx.ring.frames() <= 500, "250 ms at 2 kHz");
    }

    #[test]
    fn a_failing_device_is_tried_less_and_less_often_until_reset() {
        let t0 = Instant::now();
        let mut b = Backoff::default();
        assert!(b.due(t0), "the first try is at once");
        b.failed(t0);
        assert!(!b.due(t0 + Duration::from_millis(750)), "not at the next listing pass");
        assert!(b.due(t0 + Duration::from_millis(1500)));
        b.failed(t0 + Duration::from_millis(1500));
        assert!(!b.due(t0 + Duration::from_millis(4000)), "twice as long the second time");
        assert!(b.due(t0 + Duration::from_millis(4500)));
        for _ in 0..20 {
            b.failed(t0);
        }
        assert!(!b.due(t0 + Duration::from_secs(29)) && b.due(t0 + Duration::from_secs(30)), "never longer than 30 s");
        b.reset();
        assert!(b.due(t0), "a changed device or source tries at once");
    }

    /// The thread the test opener's stream was dropped on.
    static CLOSED_ON: Mutex<Option<String>> = Mutex::new(None);

    struct Held;
    impl Drop for Held {
        fn drop(&mut self) {
            *CLOSED_ON.lock().unwrap() = std::thread::current().name().map(str::to_string);
        }
    }

    fn slow_open(device: Option<&str>) -> Result<(Box<dyn std::any::Any>, Input)> {
        std::thread::sleep(Duration::from_millis(300));
        match device {
            Some("broken") => Err(anyhow!("no such device")),
            _ => Ok((Box::new(Held), Input::unplayed())),
        }
    }

    fn wait(sound: &mut Sound) -> Opening {
        let deadline = Instant::now() + Duration::from_secs(5);
        while sound.pending() {
            assert!(Instant::now() < deadline, "opening never finished");
            sound.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        sound.poll()
    }

    #[test]
    fn a_device_opens_and_closes_on_its_own_thread_without_making_the_caller_wait() {
        let at = Instant::now();
        let mut sound = Sound::open(None, slow_open);
        assert!(at.elapsed() < Duration::from_millis(200), "returned before the device was open");
        assert!(matches!(sound.poll(), Opening::Pending));
        assert!(matches!(wait(&mut sound), Opening::Open(_)));
        assert!(CLOSED_ON.lock().unwrap().is_none(), "kept open");
        drop(sound);
        let deadline = Instant::now() + Duration::from_secs(5);
        while CLOSED_ON.lock().unwrap().is_none() {
            assert!(Instant::now() < deadline, "the device was never closed");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(CLOSED_ON.lock().unwrap().as_deref(), Some("sound-device"), "closed on the thread that opened it");

        let mut broken = Sound::open(Some("broken".into()), slow_open);
        assert!(matches!(wait(&mut broken), Opening::Failed(e) if e == "no such device"));
    }

    #[test]
    fn ring_wraps_around() {
        let (mut tx, mut rx) = ring(4);
        let mut out = Vec::new();
        for round in 0..10 {
            let a = round as f32;
            assert_eq!(tx.write(&[a, -a, a + 0.5, -a - 0.5, a + 0.25, -a - 0.25]), 0);
            out.clear();
            assert!(rx.pop(&mut out) && rx.pop(&mut out) && rx.pop(&mut out));
            assert!(!rx.pop(&mut out));
            assert_eq!(out, vec![a, -a, a + 0.5, -a - 0.5, a + 0.25, -a - 0.25]);
        }
    }

    #[test]
    fn a_full_ring_drops_the_newest_and_says_so() {
        let (mut tx, mut rx) = ring(2);
        assert_eq!(tx.write(&[1.0, 1.0, 2.0, 2.0, 3.0, 3.0]), 2);
        let mut out = Vec::new();
        while rx.pop(&mut out) {}
        assert_eq!(out, vec![1.0, 1.0, 2.0, 2.0]);
        // Room again after reading.
        assert_eq!(tx.write(&[4.0, 4.0]), 0);
    }

    #[test]
    fn an_empty_ring_plays_silence_and_waits_for_the_start_again() {
        let (mut tx, mut rx) = pipe(1000);
        let mut out = Vec::new();
        tx.push(1000, &[0.5; 140]); // 70 ms
        rx.pull(60, &mut out);
        assert!(out.iter().all(|&s| s == 0.5));
        // Ten frames left of the 70: the next pull runs short and fills silence.
        rx.pull(20, &mut out);
        assert_eq!(out.len(), 40);
        assert!(out[..20].iter().all(|&s| s == 0.5) && out[20..].iter().all(|&s| s == 0.0));
        // A little more is not yet 60 ms.
        tx.push(1000, &[0.5; 40]);
        rx.pull(5, &mut out);
        assert!(out.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn conversion_carries_across_blocks_and_matches_one_block() {
        let ramp: Vec<f32> = (0..100).flat_map(|i| [i as f32, -(i as f32)]).collect();
        let mut whole = Vec::new();
        Resampler::new(1500).convert(1000, &ramp, &mut whole);
        let mut parts = Vec::new();
        let mut r = Resampler::new(1500);
        for block in ramp.chunks(14) {
            r.convert(1000, block, &mut parts);
        }
        assert_eq!(parts, whole);
        // Output frames are 2/3 of an input frame apart.
        for (i, f) in whole.chunks(2).enumerate() {
            assert!((f[0] - i as f32 * 2.0 / 3.0).abs() < 1e-3 && f[0] == -f[1]);
        }
        assert!(whole.len() / 2 >= 148);
    }

    #[test]
    fn a_new_rate_flushes_what_was_queued() {
        let (mut tx, mut rx) = pipe(1000);
        let mut out = Vec::new();
        tx.push(1000, &[0.5; 400]);
        // A different rate starts again: the old sound is gone and playing waits for the start.
        tx.push(500, &[0.25; 20]);
        rx.pull(5, &mut out);
        assert!(out.iter().all(|&s| s == 0.0));
        assert_eq!(rx.ring.frames(), 18, "only the new sound, doubled to the device's rate");
    }
}
