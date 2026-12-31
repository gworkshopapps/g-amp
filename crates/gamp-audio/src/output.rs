//! The sound card side: a callback that takes samples from the ring
//! buffer, applies volume and balance, and feeds the analysis tap. It never
//! allocates or waits for a lock; settings arrive through atomics.

use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};

/// Shared between the player, the decoder thread and the output.
pub struct Shared {
    volume: AtomicU32,
    balance: AtomicU32,
    pub paused: AtomicBool,
    /// Set by the decoder to drop everything buffered (seek, stop).
    pub flush: AtomicBool,
    /// Frames taken from the ring (played or flushed).
    pub frames_read: AtomicU64,
    /// Times the sound wasn't ready when the device wanted it.
    pub underruns: AtomicU64,
    /// Times the output was opened again, or moved to another device.
    pub reconnected: AtomicU64,
    /// The music ran out in the middle: silent until the decoder has a few
    /// seconds ready again. Playing each bit as it trickles in would tremble.
    pub refilling: AtomicBool,
    /// There is no device to play on (yet).
    pub silent: AtomicBool,
    /// The last times the system asked for sound late, or left a piece out
    /// (macOS). Written by the output's callback, so no locks: see `Late`.
    late: [AtomicU64; LATE_KEPT],
    late_count: AtomicU64,
    /// The output was just started: the time before that is no delay.
    started: AtomicBool,
    pub rate: AtomicU32,
    /// New EQ settings for the output to take up.
    pub eq: std::sync::Mutex<Option<crate::EqSettings>>,
    /// Frames in the sound card, not heard yet (Linux, where they are many).
    pub waiting: AtomicU32,
    /// Crossfade length, read by the decoder.
    pub crossfade_ms: AtomicU32,
    /// A new ring to play from, whose first frame is this one of
    /// `frames_read`: the output goes over to it at the very sample it's at.
    pub ring: std::sync::Mutex<Option<(rtrb::Consumer<f32>, u64)>>,
    /// The ring before, for the decoder to free (never in the callback).
    pub old_ring: std::sync::Mutex<Option<rtrb::Consumer<f32>>>,
    /// Everything taken from the ring (left), silence where it was empty.
    #[cfg(test)]
    pub heard: std::sync::Mutex<Vec<f32>>,
}

impl Shared {
    pub fn new() -> Shared {
        Shared {
            volume: AtomicU32::new(0.8f32.to_bits()),
            balance: AtomicU32::new(0f32.to_bits()),
            paused: AtomicBool::new(true),
            flush: AtomicBool::new(false),
            frames_read: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            reconnected: AtomicU64::new(0),
            refilling: AtomicBool::new(false),
            silent: AtomicBool::new(false),
            late: [const { AtomicU64::new(0) }; LATE_KEPT],
            late_count: AtomicU64::new(0),
            started: AtomicBool::new(true),
            rate: AtomicU32::new(48000),
            eq: std::sync::Mutex::new(None),
            waiting: AtomicU32::new(0),
            crossfade_ms: AtomicU32::new(0),
            ring: std::sync::Mutex::new(None),
            old_ring: std::sync::Mutex::new(None),
            #[cfg(test)]
            heard: Default::default(),
        }
    }
    /// The latest late requests, oldest first, and how many there were in all.
    pub fn late(&self) -> (u64, Vec<Late>) {
        let n = self.late_count.load(Ordering::Acquire);
        let kept = (n.saturating_sub(LATE_KEPT as u64)..n).map(|i| Late::unpack(self.late[i as usize % LATE_KEPT].load(Ordering::Relaxed)));
        (n, kept.collect())
    }

    fn note_late(&self, late: Late) {
        let n = self.late_count.load(Ordering::Relaxed);
        self.late[n as usize % LATE_KEPT].store(late.pack(), Ordering::Relaxed);
        self.late_count.store(n + 1, Ordering::Release);
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume.load(Ordering::Relaxed))
    }
    pub fn set_volume(&self, v: f32) {
        self.volume.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed)
    }
    pub fn balance(&self) -> f32 {
        f32::from_bits(self.balance.load(Ordering::Relaxed))
    }
    pub fn set_balance(&self, b: f32) {
        self.balance.store(b.clamp(-1.0, 1.0).to_bits(), Ordering::Relaxed)
    }
}

const LATE_KEPT: usize = 32;

/// One time the system asked for sound late.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Late {
    /// When, in seconds since 1970.
    pub at: u64,
    /// How much later than due it asked.
    pub wait_ms: u16,
    /// How much the device had moved on without sound: heard as a click or a
    /// twitch. 0: it was late, but still in time.
    pub lost_ms: u16,
}

impl Late {
    fn pack(self) -> u64 {
        self.at << 32 | u64::from(self.wait_ms) << 16 | u64::from(self.lost_ms)
    }
    fn unpack(v: u64) -> Late {
        Late { at: v >> 32, wait_ms: (v >> 16) as u16, lost_ms: v as u16 }
    }
}

/// Compares when each block of sound was asked for with when it was due.
#[derive(Default)]
struct Pace {
    /// The last block: when it was asked for, its place on the device's own
    /// clock, and how long it lasts (seconds).
    last: Option<(f64, f64, f64)>,
}

impl Pace {
    /// (waited, lost) in seconds when this block came late.
    fn step(&mut self, asked: f64, device: f64, len: f64) -> Option<(f64, f64)> {
        let (a, d, l) = self.last.replace((asked, device, len))?;
        let (wait, lost) = ((asked - a - l).max(0.0), (device - d - l).max(0.0));
        // The device's clock is exact; asking wavers by a few milliseconds.
        (lost > 0.002 || wait > l).then_some((wait, lost))
    }
}

/// Whether the card ran out of sound between two requests (Linux; not every
/// sound system says so): more time went by than there was sound in hand.
#[derive(Default)]
struct Dry {
    /// The last request: when, and how much there was then, with its answer (seconds).
    last: Option<(f64, f64)>,
}

impl Dry {
    fn step(&mut self, asked: f64, waiting: f64, len: f64) -> bool {
        let last = self.last.replace((asked, waiting + len));
        // (Asking wavers by a few milliseconds.)
        last.is_some_and(|(at, had)| asked - at > had + 0.005)
    }
}

/// How much sound the system asks for at a time on a Mac: about 20 ms. Its
/// own choice is half that, which a busy moment uses up sooner.
fn mac_block(rate: u32, supported: &cpal::SupportedBufferSize) -> cpal::BufferSize {
    match *supported {
        cpal::SupportedBufferSize::Range { min, max } if min <= max => cpal::BufferSize::Fixed((1024 * (rate / 44_100).max(1)).clamp(min, max)),
        _ => cpal::BufferSize::Default,
    }
}

/// The same on Linux: about 45 ms, and two of them in hand. A sound card's own
/// choice can be a quarter of that: being 10 ms late once was a crackle.
/// ALSA's mixer has blocks of its own size, but more of them when it's left to
/// choose: asked for two of its small ones, it would have less in hand.
fn linux_block(rate: u32, supported: &cpal::SupportedBufferSize) -> cpal::BufferSize {
    let block = 2048 * (rate / 44_100).max(1);
    match *supported {
        cpal::SupportedBufferSize::Range { min, max } if (min..=max).contains(&block) => cpal::BufferSize::Fixed(block),
        _ => cpal::BufferSize::Default,
    }
}

/// Where the sound goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OutputKind {
    /// The system's default output device.
    Device,
    /// Nowhere, at the pace of a real device (tests and headless runs).
    Null,
    /// Nowhere, as fast as possible (tests).
    NullFast,
}

struct Tap {
    shared: Arc<Shared>,
    ring: rtrb::Consumer<f32>,
    analysis: rtrb::Producer<f32>,
    limiter: Limiter,
    eq: crate::eq::Equalizer,
    /// Music has come out since the last flush, so running out is a gap.
    flowing: bool,
}

/// Eases loud peaks down instead of cutting them off flat (which is what
/// makes heavy bass crackle and strain speakers): the level drops at once
/// to keep peaks under `CEILING`, holds a twentieth of a second (longer
/// than the deepest bass wave, so the next peak needs no squeeze) for as
/// long as the music stays that loud, then comes back over a quarter second.
struct Limiter {
    gain: f32,
    release: f32,
    hold: u32,
    held: u32,
    /// The volume left and right, and Pause (0) or Play (1), on their way to
    /// where they were set: a jump between two samples is a crackle.
    level: Option<[f32; 3]>,
    /// As far as they go in a sample: all the way in 5 ms.
    step: f32,
}

/// About -1 dB: a little room below full scale.
const CEILING: f32 = 0.89;

impl Limiter {
    fn new(rate: u32) -> Limiter {
        Limiter { gain: 1.0, release: 1.0 - (-1.0 / (0.25 * rate as f32)).exp(), hold: rate / 20, held: 0, level: None, step: 200.0 / rate as f32 }
    }

    /// One sample nearer to `to`.
    #[inline]
    fn ease(&mut self, to: [f32; 3]) -> [f32; 3] {
        let l = self.level.get_or_insert(to);
        for (l, t) in l.iter_mut().zip(to) {
            *l += (t - *l).clamp(-self.step, self.step);
        }
        *l
    }

    #[inline]
    fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        let peak = l.abs().max(r.abs()) * self.gain;
        if peak > CEILING {
            self.gain *= CEILING / peak;
            self.held = self.hold;
        } else if peak > CEILING * 0.9 {
            // Still loud: coming back now would only squeeze the next peak flat.
            self.held = self.hold;
        } else if self.held > 0 {
            self.held -= 1;
        } else {
            self.gain += (1.0 - self.gain) * self.release;
        }
        (l * self.gain, r * self.gain)
    }
}

impl Tap {
    /// Fills `out` (interleaved, `channels` per frame) with up to its length
    /// in frames.
    #[inline]
    fn fill<T: SizedSample + FromSample<f32>>(&mut self, out: &mut [T], channels: usize) {
        let s = &self.shared;
        // Never waits, like the equalizer below.
        if let Some((ring, from)) = s.ring.try_lock().ok().and_then(|mut r| r.take()) {
            let old = std::mem::replace(&mut self.ring, ring);
            // What was played while the new ring was filled is in both.
            let past = (s.frames_read.load(Ordering::Acquire).saturating_sub(from) as usize * 2).min(self.ring.slots());
            if let Ok(chunk) = self.ring.read_chunk(past) {
                chunk.commit_all();
            }
            s.refilling.store(false, Ordering::Release);
            if let Ok(mut o) = s.old_ring.try_lock() {
                *o = Some(old);
            }
        }
        if s.flush.load(Ordering::Acquire) {
            let n = self.ring.slots();
            if let Ok(chunk) = self.ring.read_chunk(n) {
                chunk.commit_all();
            }
            s.frames_read.fetch_add((n / 2) as u64, Ordering::AcqRel);
            s.refilling.store(false, Ordering::Relaxed);
            s.flush.store(false, Ordering::Release);
            self.flowing = false;
        }
        // Never waits: a change held up now is taken on the next callback.
        if let Some(eq) = s.eq.try_lock().ok().and_then(|mut e| e.take()) {
            self.eq.set(eq);
        }
        let silence = T::from_sample(0.0f32);
        let paused = s.paused.load(Ordering::Relaxed);
        let faded = |l: &Limiter| paused && l.level.is_none_or(|l| l[2] <= 0.0);
        if faded(&self.limiter) || s.refilling.load(Ordering::Acquire) {
            if paused {
                self.limiter.level.get_or_insert_default()[2] = 0.0;
            }
            out.iter_mut().for_each(|o| *o = silence);
            return;
        }
        let vol = s.volume();
        let vol = vol * vol; // the slider feels linear to the ear
        let bal = s.balance();
        let (gl, gr) = (vol * (1.0 - bal.max(0.0)), vol * (1.0 + bal.min(0.0)));
        let mut played = 0u64;
        let mut starved = false;
        for frame in out.chunks_mut(channels) {
            if faded(&self.limiter) {
                // Paused, and faded out: the rest stays for later.
                frame.iter_mut().for_each(|o| *o = silence);
                continue;
            }
            let (l, r) = match (self.ring.pop(), self.ring.pop()) {
                (Ok(l), Ok(r)) => {
                    played += 1;
                    (l, r)
                }
                _ => {
                    starved = true;
                    (0.0, 0.0)
                }
            };
            #[cfg(test)]
            s.heard.lock().unwrap().push(l);
            let mut lr = [l, r];
            self.eq.process(&mut lr);
            let [l, r] = lr;
            let _ = self.analysis.push((l + r) * 0.5);
            let [vl, vr, on] = self.limiter.ease([gl, gr, if paused { 0.0 } else { 1.0 }]);
            let (l, r) = self.limiter.run(l * vl * on, r * vr * on);
            if channels == 1 {
                frame[0] = T::from_sample((l + r) * 0.5);
            } else {
                frame[0] = T::from_sample(l);
                frame[1] = T::from_sample(r);
                frame[2..].iter_mut().for_each(|o| *o = silence);
            }
        }
        if played > 0 {
            s.frames_read.fetch_add(played, Ordering::AcqRel);
            self.flowing = true;
        }
        if starved && std::mem::take(&mut self.flowing) {
            s.refilling.store(true, Ordering::Release);
        }
    }
}

/// How long the output stays open after playback stops or pauses.
const REST_AFTER: Duration = Duration::from_secs(5);

/// How often a lost output is looked for again.
const RETRY_AFTER: Duration = Duration::from_secs(1);

/// An open sound device.
struct Opened {
    /// None: closed because its device is gone (Linux).
    stream: Option<cpal::Stream>,
    rate: u32,
    /// Set when the device went away (or stopped being the default one, where
    /// the system doesn't move the sound over by itself).
    lost: Arc<AtomicBool>,
}

/// Whether a stream is finished after this error, and needs opening again.
fn is_lost(kind: cpal::ErrorKind) -> bool {
    use cpal::ErrorKind::*;
    if cfg!(target_os = "linux") {
        // ALSA streams carry on after anything else.
        return kind == DeviceNotAvailable;
    }
    !matches!(kind, Xrun | RealtimeDenied | DeviceChanged)
}

/// Opens the default output and starts it. `rate`: the rate the decoder already
/// works at, kept when opening again (the system converts for the new device);
/// None takes the device's own.
fn open(tap: &Arc<Mutex<Tap>>, rate: Option<u32>) -> anyhow::Result<Opened> {
    let device = cpal::default_host().default_output_device().ok_or_else(|| anyhow::anyhow!("no sound output device"))?;
    let config = device.default_output_config()?;
    let channels = config.channels() as usize;
    let mut stream_config: cpal::StreamConfig = config.config();
    stream_config.buffer_size = if cfg!(target_os = "macos") {
        mac_block(config.sample_rate(), config.buffer_size())
    } else if cfg!(target_os = "linux") {
        linux_block(config.sample_rate(), config.buffer_size())
    } else {
        cpal::BufferSize::Default
    };
    match rate {
        Some(rate) => stream_config.sample_rate = rate,
        None => {
            let mut tap = tap.lock().unwrap();
            tap.limiter = Limiter::new(config.sample_rate());
            tap.eq.set_rate(config.sample_rate());
        }
    }
    log::info!("audio output: {} Hz, blocks {:?} of {:?}", stream_config.sample_rate, stream_config.buffer_size, config.buffer_size());
    let lost = Arc::new(AtomicBool::new(false));
    let shared = tap.lock().unwrap().shared.clone();
    macro_rules! build {
        ($t:ty) => {{
            let (tap, lost, shared) = (tap.clone(), lost.clone(), shared.clone());
            let (timing, mut pace, mut zero) = (shared.clone(), Pace::default(), None);
            let since = Instant::now();
            // Told by the system, or seen by the clock: one gap, counted once.
            let told = Arc::new(AtomicBool::new(false));
            let (heard, mut dry, mut counted) = (told.clone(), Dry::default(), None::<Instant>);
            device.build_output_stream(
                stream_config,
                // Only ever held up while one stream takes over from another.
                move |data: &mut [$t], info: &cpal::OutputCallbackInfo| {
                    if cfg!(target_os = "macos") {
                        let (now, clock) = (Instant::now(), info.timestamp().callback);
                        let (now0, clock0) = *zero.get_or_insert((now, clock));
                        if timing.started.swap(false, Ordering::AcqRel) {
                            pace = Pace::default();
                        }
                        let len = (data.len() / channels) as f64 / stream_config.sample_rate as f64;
                        let late = pace.step((now - now0).as_secs_f64(), clock.duration_since(clock0).as_secs_f64(), len);
                        if let Some((wait, lost)) = late.filter(|_| !timing.paused.load(Ordering::Relaxed)) {
                            let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                            timing.note_late(Late { at, wait_ms: (wait * 1000.0).round() as u16, lost_ms: (lost * 1000.0).round() as u16 });
                        }
                    }
                    if cfg!(target_os = "linux") {
                        let t = info.timestamp();
                        let len = (data.len() / channels) as f64 / stream_config.sample_rate as f64;
                        let waiting = t.playback.duration_since(t.callback).as_secs_f64();
                        let ran_dry = dry.step(since.elapsed().as_secs_f64(), waiting, len);
                        // (Half a block: it's looked at somewhere between two requests.)
                        timing.waiting.store(((waiting + len / 2.0).min(0.5) * stream_config.sample_rate as f64) as u32, Ordering::Relaxed);
                        // (The start of a stream is no gap, nor is a pause.)
                        let playing = !timing.paused.load(Ordering::Relaxed) && since.elapsed() > Duration::from_secs(1);
                        // (Seen first, told a block later: still the same one.)
                        let another = counted.is_none_or(|t| t.elapsed() > Duration::from_millis(300));
                        if (heard.swap(false, Ordering::AcqRel) || ran_dry) && playing && another {
                            counted = Some(Instant::now());
                            timing.underruns.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    match tap.try_lock() {
                        Ok(mut tap) => tap.fill(data, channels),
                        Err(_) => data.fill(<$t as FromSample<f32>>::from_sample_(0.0f32)),
                    }
                },
                move |e| {
                    log::warn!("audio output: {e}");
                    if e.kind() == cpal::ErrorKind::Xrun {
                        if cfg!(target_os = "linux") {
                            told.store(true, Ordering::Release);
                        } else {
                            shared.underruns.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    if e.kind() == cpal::ErrorKind::DeviceChanged {
                        shared.reconnected.fetch_add(1, Ordering::Relaxed);
                    }
                    if is_lost(e.kind()) {
                        lost.store(true, Ordering::Release);
                    }
                },
                None,
            )?
        }};
    }
    // A device that won't have that size gets its own.
    macro_rules! build_any {
        ($t:ty) => {{
            let first = (|| -> anyhow::Result<cpal::Stream> { Ok(build!($t)) })();
            match first {
                Err(e) if cfg!(target_os = "linux") && stream_config.buffer_size != cpal::BufferSize::Default => {
                    log::info!("audio output: {:?} refused ({e})", stream_config.buffer_size);
                    stream_config.buffer_size = cpal::BufferSize::Default;
                    build!($t)
                }
                r => r?,
            }
        }};
    }
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => build_any!(f32),
        cpal::SampleFormat::I16 => build_any!(i16),
        cpal::SampleFormat::U16 => build_any!(u16),
        cpal::SampleFormat::I32 => build_any!(i32),
        cpal::SampleFormat::F64 => build_any!(f64),
        other => anyhow::bail!("unsupported output format {other:?}"),
    };
    shared.started.store(true, Ordering::Release);
    stream.play()?;
    Ok(Opened { stream: Some(stream), rate: stream_config.sample_rate, lost })
}

/// Starts the output; returns its sample rate. The stream lives on its
/// own thread for the life of the program.
pub fn start(kind: OutputKind, shared: Arc<Shared>, ring: rtrb::Consumer<f32>, analysis: rtrb::Producer<f32>) -> anyhow::Result<u32> {
    let tap = Tap { shared: shared.clone(), ring, analysis, limiter: Limiter::new(48000), eq: crate::eq::Equalizer::new(48000, Default::default()), flowing: false };
    if kind != OutputKind::Device {
        let rate = 48000;
        shared.rate.store(rate, Ordering::Relaxed);
        std::thread::Builder::new().name("gamp-null-output".into()).spawn(move || null_output(tap, rate, kind == OutputKind::NullFast))?;
        return Ok(rate);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let shared_out = shared.clone();
    std::thread::Builder::new().name("gamp-output".into()).spawn(move || {
        let tap = Arc::new(Mutex::new(tap));
        match open(&tap, None) {
            Ok(out) => {
                let _ = tx.send(out.rate);
                keep_open(out, &tap, &shared_out);
            }
            // No sound device yet (headphones still off, a screen asleep): the
            // music waits, and starts when there is one.
            Err(e) => {
                log::warn!("audio output: none yet: {e}");
                let rate = 48000;
                let _ = tx.send(rate);
                keep_open(Opened { stream: None, rate, lost: Arc::new(AtomicBool::new(true)) }, &tap, &shared_out);
            }
        }
    })?;
    let rate = rx.recv()?;
    shared.rate.store(rate, Ordering::Relaxed);
    Ok(rate)
}

/// Rests the output while nothing plays (an open one keeps the computer
/// awake: macOS and Windows both count it as playing) and opens it again
/// when its device goes away.
fn keep_open(mut out: Opened, tap: &Arc<Mutex<Tap>>, shared: &Shared) -> ! {
    let (mut on, mut active) = (true, Instant::now());
    let mut tried: Option<Instant> = None;
    let mut told = false; // each loss is logged once
    loop {
        std::thread::park_timeout(Duration::from_millis(50));
        // A flush (stop, seek, new track) needs the output to take it.
        if !shared.paused.load(Ordering::Relaxed) || shared.flush.load(Ordering::Acquire) {
            active = Instant::now();
        }
        let want = active.elapsed() < REST_AFTER;
        if want && out.lost.load(Ordering::Acquire) && tried.is_none_or(|t| t.elapsed() >= RETRY_AFTER) {
            if cfg!(target_os = "linux") {
                // Nothing more comes out of it, and held open it can keep the
                // card from coming back.
                out.stream = None;
            }
            match open(tap, Some(out.rate)) {
                Ok(new) => {
                    log::info!("audio output: opened again");
                    told = false;
                    shared.reconnected.fetch_add(1, Ordering::Relaxed);
                    // The old one goes only now that the new one plays.
                    out = new;
                    on = true;
                    shared.silent.store(false, Ordering::Relaxed);
                }
                Err(e) => {
                    if !std::mem::replace(&mut told, true) {
                        log::warn!("audio output: couldn't open it again yet: {e:#}");
                    }
                    shared.silent.store(true, Ordering::Relaxed);
                    // The old one stays; on a Mac it can carry on by itself
                    // once there is a device again.
                    if let Some(stream) = &out.stream {
                        let _ = stream.play();
                    }
                }
            }
            tried = Some(Instant::now());
        }
        if want != on {
            if let Some(stream) = &out.stream {
                if want {
                    shared.started.store(true, Ordering::Release);
                }
                let r = if want { stream.play() } else { stream.pause() };
                if let Err(e) = r {
                    log::warn!("audio output: {e}");
                    if want {
                        out.lost.store(true, Ordering::Release);
                    }
                }
            }
            on = want;
        }
    }
}

fn null_output(mut tap: Tap, rate: u32, fast: bool) {
    let block = (rate / 100) as usize; // 10 ms
    let mut buf = vec![0f32; block * 2];
    loop {
        tap.fill(&mut buf, 2);
        std::thread::sleep(if fast { Duration::from_micros(200) } else { Duration::from_millis(10) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hiccups and a move the system made itself leave the stream alone.
    #[test]
    fn only_a_dead_stream_is_opened_again() {
        use cpal::ErrorKind::*;
        assert!(is_lost(DeviceNotAvailable));
        assert_eq!(is_lost(StreamInvalidated), !cfg!(target_os = "linux"));
        assert!(![Xrun, RealtimeDenied, DeviceChanged].into_iter().any(is_lost));
    }

    /// More than a card's own choice where it can be had, never less.
    #[test]
    fn linux_blocks_are_big_or_the_systems_own() {
        use cpal::{BufferSize::*, SupportedBufferSize::*};
        assert_eq!(linux_block(48_000, &Range { min: 16, max: 262_144 }), Fixed(2048));
        assert_eq!(linux_block(192_000, &Range { min: 16, max: 262_144 }), Fixed(8192));
        assert_eq!(linux_block(48_000, &Range { min: 1024, max: 1024 }), Default, "ALSA's mixer");
        assert_eq!(linux_block(48_000, &Unknown), Default);
    }

    /// By the clock alone, whatever the sound system says.
    #[test]
    fn a_card_that_ran_dry_is_seen() {
        let (mut d, len) = (Dry::default(), 0.043);
        // Asked every 43 ms, with one block still waiting.
        assert!((0..50).all(|i| !d.step(i as f64 * len + (i % 3) as f64 * 0.003, len, len)));
        // 70 ms late with 86 in hand: no harm. Then 120: silence for a moment.
        let t = 49.0 * len;
        assert!(!d.step(t + 0.07, 0.016, len));
        assert!(d.step(t + 0.07 + 0.12, 0.0, len));
        assert!(!d.step(t + 0.07 + 0.12 + len, 0.0, len + 0.001));
    }

    #[test]
    fn late_requests_are_noted_and_steady_ones_are_not() {
        let (mut p, len) = (Pace::default(), 0.02);
        // On time, give or take a few milliseconds.
        for i in 0..50 {
            let t = i as f64 * len;
            assert_eq!(p.step(t + (i % 3) as f64 * 0.003, t, len), None, "block {i}");
        }
        // Asked for 30 ms late, but the device lost nothing.
        let (wait, lost) = p.step(1.03, 1.0, len).unwrap();
        assert!((0.02..0.04).contains(&wait) && lost < 0.001, "{wait} {lost}");
        assert_eq!(p.step(1.03, 1.02, len), None);
        // A whole block left out.
        let (_, lost) = p.step(1.06, 1.06, len).unwrap();
        assert!((lost - 0.02).abs() < 0.001, "{lost}");

        let s = Shared::new();
        for i in 0..40u16 {
            s.note_late(Late { at: 1_800_000_000 + u64::from(i), wait_ms: i, lost_ms: 65_535 });
        }
        let (n, kept) = s.late();
        assert_eq!((n, kept.len()), (40, LATE_KEPT));
        assert_eq!(kept[LATE_KEPT - 1], Late { at: 1_800_000_039, wait_ms: 39, lost_ms: 65_535 });
        assert_eq!(kept[0].wait_ms, 8);
    }

    #[test]
    fn the_mac_block_stays_in_what_the_device_takes() {
        use cpal::{BufferSize::*, SupportedBufferSize::*};
        assert_eq!(mac_block(48_000, &Range { min: 15, max: 4096 }), Fixed(1024));
        assert_eq!(mac_block(96_000, &Range { min: 15, max: 4096 }), Fixed(2048));
        assert_eq!(mac_block(48_000, &Range { min: 15, max: 512 }), Fixed(512));
        assert_eq!(mac_block(48_000, &Unknown), Default);
    }

    /// On the real sound card, silently: the music goes on where it was after
    /// the output is lost. `cargo test -p gamp-audio -- --ignored`
    #[test]
    #[ignore = "needs a sound device"]
    fn a_lost_output_is_opened_again() {
        let shared = Arc::new(Shared::new());
        shared.set_volume(0.0);
        shared.paused.store(false, Ordering::Relaxed);
        let (mut tx, ring) = rtrb::RingBuffer::<f32>::new(192_000 * 2 * 5);
        while tx.push(0.1).is_ok() {}
        let (analysis, _rx) = rtrb::RingBuffer::<f32>::new(16);
        let tap = Tap { shared: shared.clone(), ring, analysis, limiter: Limiter::new(48000), eq: crate::eq::Equalizer::new(48000, Default::default()), flowing: false };
        let tap = Arc::new(Mutex::new(tap));
        let out = open(&tap, None).unwrap();
        let (first, rate) = (Arc::downgrade(&out.lost), out.rate as f64);
        let (tap, s) = (tap.clone(), shared.clone());
        std::thread::spawn(move || keep_open(out, &tap, &s));
        let heard = || {
            let from = shared.frames_read.load(Ordering::Acquire);
            std::thread::sleep(Duration::from_secs(1));
            (shared.frames_read.load(Ordering::Acquire) - from) as f64 / rate
        };
        assert!(heard() > 0.5, "nothing played to begin with");
        first.upgrade().unwrap().store(true, Ordering::Release);
        std::thread::sleep(Duration::from_secs(1));
        assert!(first.upgrade().is_none(), "the old stream is still there");
        let after = heard();
        assert!((0.8..1.2).contains(&after), "played {after} s in a second");
    }

    /// A bass note far over full scale comes out under it, with no flat tops.
    #[test]
    fn the_limiter_eases_peaks_under_full_scale() {
        let mut lim = Limiter::new(48000);
        let mut top = 0f32;
        let mut flat = 0;
        let mut last = 0f32;
        for i in 0..48000 {
            let x = 1.8 * (std::f32::consts::TAU * 50.0 * i as f32 / 48000.0).sin();
            let (y, _) = lim.run(x, x);
            top = top.max(y.abs());
            if i > 4800 && y == last {
                flat += 1;
            }
            last = y;
        }
        assert!(top <= CEILING + 1e-3, "{top}");
        assert!(flat < 10, "{flat} samples held flat");
        // Quiet music passes untouched.
        let mut lim = Limiter::new(48000);
        assert_eq!(lim.run(0.5, -0.4), (0.5, -0.4));
    }

    #[test]
    fn music_that_ran_out_waits_for_more() {
        let shared = Arc::new(Shared::new());
        shared.paused.store(false, Ordering::Relaxed);
        let (mut tx, ring) = rtrb::RingBuffer::<f32>::new(64);
        let (analysis, _rx) = rtrb::RingBuffer::<f32>::new(64);
        let mut tap = Tap { shared: shared.clone(), ring, analysis, limiter: Limiter::new(48000), eq: crate::eq::Equalizer::new(48000, Default::default()), flowing: false };
        let mut play = |n: usize| {
            let mut out = [0f32; 16];
            (0..n).for_each(|_| tx.push(0.1).unwrap());
            tap.fill(&mut out, 2);
            out.iter().filter(|v| **v > 0.02).count()
        };
        assert_eq!((play(0), play(16), play(8)), (0, 16, 8), "nothing to wait for before the first sound");
        assert_eq!((play(8), play(8)), (0, 0), "a trickle isn't played bit by bit");
        shared.refilling.store(false, Ordering::Relaxed);
        assert_eq!(play(0), 16, "it goes on where it was");
        assert_eq!(play(0), 0);
        shared.flush.store(true, Ordering::Relaxed);
        assert_eq!((play(0), play(16)), (0, 16), "a new song starts at once");
    }
}
#[cfg(test)]
#[path = "round2_output.rs"]
mod round2_output;
