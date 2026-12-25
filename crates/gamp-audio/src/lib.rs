// "And it came to pass, when the evil spirit from God was upon Saul, that David took an harp, and played with his hand: so Saul was refreshed, and was well, and the evil spirit departed from him." 1 Samuel 16:23 (KJV)
//! Gamp's audio engine.
//!
//! A decoder thread reads the current track (any [`Input`]), turns it into
//! stereo, runs Winamp's equalizer, converts to the output's sample rate and
//! fills a lock-free ring buffer. The output callback drains it, applies
//! volume and balance, and copies what it plays to an analysis tap for the
//! visualizers. The next track can be queued so playback is gapless.

pub mod analysis;
pub mod decode;
pub mod eq;
pub mod output;
pub mod resample;
mod stretch; pub use stretch::Stretch;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select};

pub use decode::{set_replay_gain, Format, Input};
pub use eq::EqSettings;
pub use output::OutputKind;

use decode::Source;
use output::Shared;
use resample::Resampler;

/// Five seconds of audio in the ring, so a busy computer (swapping, a
/// disk under load) doesn't make the music skip. The EQ, volume and pause
/// act at the output, after the ring, so they still answer at once.
const RING_SECONDS: f32 = 5.0;
/// After the music ran out, how much is ready before it goes on.
const REFILL_SECONDS: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Stopped,
    Playing,
    Paused,
}

#[derive(Clone, Debug)]
pub enum Event {
    /// A track began to be heard (also after a gapless change).
    Started { id: u64, format: Format },
    /// A track finished playing to its end.
    Finished { id: u64 },
    Error { id: u64, message: String },
}

#[derive(Clone, Debug)]
pub struct Status {
    pub state: State,
    pub track: Option<u64>,
    pub position: f64,
    pub format: Option<Format>,
}

enum Cmd {
    Load { id: u64, input: Input, play: bool, speed: f32, start: f64 },
    Queue { id: u64, input: Input, speed: f32, start: f64 },
    /// The heard track's speed, now.
    Speed(f32),
    Unqueue,
    Play,
    Pause,
    Stop,
    Seek(f64),
}

/// One stretch of the ring's timeline: track `id` starts being heard when
/// `start` frames have been read, at `base` seconds into it.
#[derive(Clone)]
struct Segment {
    start: u64,
    id: u64,
    base: f64,
    format: Format,
    /// Seconds of the track per second heard.
    speed: f64,
}

impl Segment {
    fn at(&self, frames: u64, rate: f64) -> f64 {
        self.base + frames.saturating_sub(self.start) as f64 * self.speed / rate
    }
}

#[derive(Default)]
struct Timeline {
    segments: VecDeque<Segment>,
    /// Frames written once the last track ended (nothing queued).
    end: Option<u64>,
    state: Option<State>,
}

pub struct Player {
    cmd: Sender<Cmd>,
    shared: Arc<Shared>,
    timeline: Arc<Mutex<Timeline>>,
    events: Receiver<Event>,
    analysis: Mutex<analysis::Tap>,
    next_id: std::sync::atomic::AtomicU64,
    eq: Mutex<EqSettings>,
    queued: Mutex<Option<(u64, String)>>,
    /// The speed for tracks loaded or queued from now on.
    next_speed: AtomicU32,
}

impl Player {
    pub fn new(kind: OutputKind) -> anyhow::Result<Player> {
        let shared = Arc::new(Shared::new());
        // Sized for the device rate once it's known; 192 kHz worst case.
        let probe_rate = 192_000f32;
        let (producer, consumer) = rtrb::RingBuffer::<f32>::new((probe_rate * 2.0 * RING_SECONDS) as usize);
        let (ana_tx, ana_rx) = rtrb::RingBuffer::<f32>::new(16384);
        let rate = output::start(kind, shared.clone(), consumer, ana_tx)?;
        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
        let (ev_tx, ev_rx) = crossbeam_channel::unbounded();
        let timeline = Arc::new(Mutex::new(Timeline::default()));
        let worker = Worker {
            helper: None,
            pending: VecDeque::new(),
            wish: None,
            shared: shared.clone(),
            timeline: timeline.clone(),
            ring: producer,
            ring_limit: (rate as f32 * 2.0 * RING_SECONDS) as usize,
            rate,
            cmds: cmd_rx,
            events: ev_tx,
            current: None,
            done: VecDeque::new(),
            queued: None,
            opening: None,
            resampler: None,
            stretch: Stretch::new(rate),
            speeds: HashMap::new(),
            starts: HashMap::new(),
            tail: Vec::new(),
            mixed: 0,
            mixing: false,
            backlog: Vec::new(),
            written: 0,
            state: State::Stopped,
            announced: None,
        };
        std::thread::Builder::new().name("gamp-decoder".into()).spawn(move || worker.run())?;
        Ok(Player {
            cmd: cmd_tx,
            shared,
            timeline,
            events: ev_rx,
            analysis: Mutex::new(analysis::Tap::new(ana_rx)),
            next_id: 1.into(),
            eq: Mutex::new(EqSettings::default()),
            queued: Mutex::new(None),
            next_speed: AtomicU32::new(1f32.to_bits()),
        })
    }

    fn id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Replaces what is playing. Returns the track's id for events.
    pub fn load(&self, input: Input, play: bool) -> u64 {
        self.load_at(input, play, 0.0)
    }

    /// `load`, starting `start` seconds in (a CUE track, a chapter).
    pub fn load_at(&self, input: Input, play: bool, start: f64) -> u64 {
        *self.queued.lock().unwrap() = None;
        let id = self.id();
        let _ = self.cmd.send(Cmd::Load { id, input, play, speed: self.next_speed(), start });
        id
    }

    /// Plays `input` straight after the current track, with no gap.
    pub fn queue(&self, input: Input) -> u64 {
        self.queue_at(input, 0.0)
    }

    pub fn queue_at(&self, input: Input, start: f64) -> u64 {
        *self.queued.lock().unwrap() = None;
        let id = self.id();
        let _ = self.cmd.send(Cmd::Queue { id, input, speed: self.next_speed(), start });
        id
    }

    /// `queue_at`, remembering the track as `key`: see `is_queued`.
    pub fn queue_as(&self, key: String, input: Input, start: f64) -> u64 {
        let id = self.queue_at(input, start);
        *self.queued.lock().unwrap() = Some((id, key));
        id
    }

    /// The id of `key` if it's queued and not yet heard. Asking for it again would
    /// play it twice when it's already decoding behind the heard track.
    pub fn is_queued(&self, key: &str) -> Option<u64> {
        let id = self.queued_track()?;
        self.queued.lock().unwrap().as_ref().is_some_and(|(_, k)| k == key).then_some(id)
    }

    /// The track queued with a key and not heard yet.
    pub fn queued_track(&self) -> Option<u64> {
        let heard = self.status().track.unwrap_or(0);
        self.queued.lock().unwrap().as_ref().map(|(id, _)| *id).filter(|id| *id > heard)
    }

    /// Forgets the queued next track: playback stops when this one ends
    /// (even when the next one is already buffered behind it).
    pub fn unqueue(&self) {
        *self.queued.lock().unwrap() = None;
        let _ = self.cmd.send(Cmd::Unqueue);
    }

    /// Times the sound stopped short since Gamp opened (a click or a gap).
    pub fn dropouts(&self) -> u64 {
        self.shared.underruns.load(Ordering::Relaxed)
    }

    /// How often the system asked for sound late since Gamp opened, and the
    /// latest of them (macOS).
    pub fn late(&self) -> (u64, Vec<output::Late>) {
        self.shared.late()
    }

    /// How often the sound had to be connected anew, or moved to another
    /// device, since Gamp opened: heard as a gap.
    pub fn reconnected(&self) -> u64 {
        self.shared.reconnected.load(Ordering::Relaxed)
    }

    /// Whether the music waits because there is no sound device.
    pub fn no_device(&self) -> bool {
        self.shared.silent.load(Ordering::Relaxed)
    }

    pub fn play(&self) {
        let _ = self.cmd.send(Cmd::Play);
    }
    pub fn pause(&self) {
        let _ = self.cmd.send(Cmd::Pause);
    }
    pub fn stop(&self) {
        *self.queued.lock().unwrap() = None;
        let _ = self.cmd.send(Cmd::Stop);
    }
    pub fn seek(&self, secs: f64) {
        let _ = self.cmd.send(Cmd::Seek(secs));
    }

    fn next_speed(&self) -> f32 {
        f32::from_bits(self.next_speed.load(Ordering::Relaxed))
    }
    /// Playback speed (0.5..=3, pitch kept) for tracks loaded or queued
    /// from now on. Live streams always play at 1.
    pub fn set_next_speed(&self, speed: f32) {
        self.next_speed.store(speed.clamp(0.5, 3.0).to_bits(), Ordering::Relaxed);
    }
    /// The track being heard changes speed now.
    pub fn set_speed(&self, speed: f32) {
        let _ = self.cmd.send(Cmd::Speed(speed.clamp(0.5, 3.0)));
    }

    /// Seconds each track fades into the next (0: none, gapless).
    pub fn set_crossfade(&self, secs: f32) {
        self.shared.crossfade_ms.store((secs.clamp(0.0, 12.0) * 1000.0) as u32, Ordering::Relaxed);
    }

    /// 0..=1.
    pub fn set_volume(&self, v: f32) {
        self.shared.set_volume(v)
    }
    pub fn volume(&self) -> f32 {
        self.shared.volume()
    }
    /// -1 (left) ..= 1 (right).
    pub fn set_balance(&self, b: f32) {
        self.shared.set_balance(b)
    }
    pub fn balance(&self) -> f32 {
        self.shared.balance()
    }

    pub fn set_eq(&self, eq: EqSettings) {
        *self.eq.lock().unwrap() = eq;
        *self.shared.eq.lock().unwrap() = Some(eq);
    }
    pub fn eq(&self) -> EqSettings {
        *self.eq.lock().unwrap()
    }

    pub fn events(&self) -> &Receiver<Event> {
        &self.events
    }

    pub fn output_rate(&self) -> u32 {
        self.shared.rate.load(Ordering::Relaxed)
    }

    pub fn status(&self) -> Status {
        let read = self.shared.frames_read.load(Ordering::Acquire);
        let rate = self.output_rate() as f64;
        let t = self.timeline.lock().unwrap();
        let state = t.state.unwrap_or(State::Stopped);
        let seg = t.segments.iter().rev().find(|s| s.start <= read).or(t.segments.front());
        match seg {
            Some(s) => {
                let mut position = s.at(read, rate);
                if let Some(d) = s.format.duration {
                    position = position.min(d);
                }
                Status { state, track: Some(s.id), position, format: Some(s.format.clone()) }
            }
            None => Status { state, track: None, position: 0.0, format: None },
        }
    }

    /// The latest `out.len()` samples heard (mono), for visualizers.
    pub fn waveform(&self, out: &mut [f32]) {
        self.analysis.lock().unwrap().latest(out)
    }
}

type Job = Box<dyn FnOnce() + Send>;

struct Worker {
    /// Does the reading that may wait for the network (see `away`).
    helper: Option<Sender<Job>>,
    /// Commands that came during that, for after it.
    pending: VecDeque<Cmd>,
    /// Play or Pause pressed while a track opened.
    wish: Option<State>,
    shared: Arc<Shared>,
    timeline: Arc<Mutex<Timeline>>,
    ring: rtrb::Producer<f32>,
    ring_limit: usize,
    rate: u32,
    cmds: Receiver<Cmd>,
    events: Sender<Event>,
    current: Option<(u64, Source)>,
    /// The last tracks decoded to their end, kept while they may still be
    /// in the ring (see `back_to_audible`).
    done: VecDeque<(u64, Source)>,
    queued: Option<(u64, Input)>,
    /// The queued track, being opened ahead of time (network tracks take a
    /// moment to connect: opened at the very end, the change would skip).
    opening: Option<(u64, Receiver<anyhow::Result<Source>>)>,
    resampler: Option<(u32, Resampler)>,
    /// Playback speed, after resampling (pitch kept).
    stretch: Stretch,
    speeds: HashMap<u64, f32>,
    /// Where tracks begin, when not at their start.
    starts: HashMap<u64, f64>,
    /// Crossfade: the current track's last seconds, held back to be mixed
    /// under the next one's start (`mixed` samples of it used so far).
    tail: Vec<f32>,
    mixed: usize,
    mixing: bool,
    /// Converted samples that didn't fit in the ring yet.
    backlog: Vec<f32>,
    written: u64,
    state: State,
    /// The track whose Started event was sent.
    announced: Option<u64>,
}

impl Worker {
    fn run(mut self) {
        let mut decoded = Vec::new();
        loop {
            // Commands first, so controls feel instant.
            loop {
                if let Some(cmd) = self.pending.pop_front() {
                    self.command(cmd);
                    continue;
                }
                match self.cmds.try_recv() {
                    Ok(cmd) => self.command(cmd),
                    Err(crossbeam_channel::TryRecvError::Empty) => break,
                    Err(crossbeam_channel::TryRecvError::Disconnected) => return,
                }
            }
            self.announce();
            if self.current.is_none() {
                self.shared.refilling.store(false, Ordering::Release);
            }
            if self.state != State::Playing || self.current.is_none() {
                if let Ok(cmd) = self.cmds.recv_timeout(Duration::from_millis(30)) {
                    self.command(cmd);
                }
                continue;
            }
            if !self.drain_backlog() || self.filled() >= self.ring_limit {
                if let Ok(cmd) = self.cmds.recv_timeout(Duration::from_millis(5)) {
                    self.command(cmd);
                }
                continue;
            }
            let Some((id, mut source)) = self.current.take() else { continue };
            let mut into = std::mem::take(&mut decoded);
            let read = self.away(move || {
                let r = source.next(&mut into);
                (r, source, into)
            });
            let Some((read, source, into)) = read else {
                self.fell_over(id);
                continue;
            };
            decoded = into;
            let rate = source.info().rate;
            self.current = Some((id, source));
            match read {
                Ok(Some(())) => {
                    self.convert(rate, &decoded);
                    if self.queued.is_some() && self.near_end(id) {
                        self.open_queued_early();
                    }
                }
                Ok(None) => self.track_done(id),
                Err(e) => {
                    let _ = self.events.send(Event::Error { id, message: e.to_string() });
                    self.track_done(id);
                }
            }
        }
    }

    /// Runs `f`, which may wait for the network for as long as that takes, on
    /// another thread; Pause and Play are answered meanwhile, and the rest
    /// waits its turn. None: Stop or another track came instead, and what `f`
    /// gives is dropped whenever it is done (or `f` panicked).
    fn away<T: Send + 'static>(&mut self, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        if self.replaced() {
            return None;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        let job: Job = Box::new(move || {
            let _ = tx.send(f());
        });
        let helper = self.helper.get_or_insert_with(|| {
            let (tx, jobs) = crossbeam_channel::unbounded::<Job>();
            let _ = std::thread::Builder::new().name("gamp-reader".into()).spawn(move || jobs.iter().for_each(|job| job()));
            tx
        });
        let _ = helper.send(job);
        let done = self.wait(&rx);
        if done.is_none() {
            // Still at it, or gone: the next reading gets a thread of its own.
            self.helper = None;
        }
        done
    }

    /// What `rx` brings, with the controls answering meanwhile: see `away`.
    fn wait<T>(&mut self, rx: &Receiver<T>) -> Option<T> {
        while !self.replaced() {
            select! {
                recv(rx) -> done => return done.ok(),
                recv(self.cmds) -> cmd => match cmd {
                    Ok(Cmd::Pause) => {
                        self.wish = Some(State::Paused);
                        self.command(Cmd::Pause);
                    }
                    Ok(Cmd::Play) => {
                        self.wish = Some(State::Playing);
                        if self.state == State::Paused {
                            self.set_state(State::Playing);
                        }
                    }
                    Ok(cmd @ (Cmd::Stop | Cmd::Load { .. })) => {
                        // What was still to be done was for the track before.
                        self.pending.clear();
                        self.pending.push_back(cmd);
                    }
                    Ok(cmd) => self.pending.push_back(cmd),
                    // Gamp is closing.
                    Err(_) => return None,
                },
                default(Duration::from_millis(50)) => self.announce(),
            }
        }
        None
    }

    /// Whether Stop or another track is waiting.
    fn replaced(&self) -> bool {
        self.pending.iter().any(|c| matches!(c, Cmd::Stop | Cmd::Load { .. }))
    }

    /// `away` gave nothing for track `id`: that's an error only when nobody asked for it.
    fn fell_over(&mut self, id: u64) {
        if !self.replaced() {
            let _ = self.events.send(Event::Error { id, message: "couldn't be decoded".into() });
            self.track_done(id);
        }
    }

    fn filled(&self) -> usize {
        self.ring.buffer().capacity() - self.ring.slots()
    }

    fn convert(&mut self, rate: u32, samples: &[f32]) {
        let out = self.rate;
        let r = match &mut self.resampler {
            Some((r_rate, r)) if *r_rate == rate => r,
            slot => &mut slot.insert((rate, Resampler::new(rate, out))).1,
        };
        let mut converted = Vec::new();
        r.push(samples, |s| converted.extend_from_slice(s));
        self.route(&converted);
        self.drain_backlog();
    }

    fn crossfade_secs(&self) -> f64 {
        self.shared.crossfade_ms.load(Ordering::Relaxed) as f64 / 1000.0
    }

    /// A track's speed; live streams can't run ahead, so they stay at 1.
    fn speed_of(&self, id: u64, format: &Format) -> f32 {
        if format.seekable { self.speeds.get(&id).copied().unwrap_or(1.0) } else { 1.0 }
    }

    /// Converted audio on to the ring, through the speed change and the
    /// crossfade.
    fn route(&mut self, converted: &[f32]) {
        let speed = self.current.as_ref().map(|(id, s)| self.speed_of(*id, s.info())).unwrap_or(1.0);
        self.stretch.set_speed(speed);
        let mut stretched = Vec::new();
        let audio: &[f32] = if self.stretch.is_passthrough() {
            converted
        } else {
            self.stretch.push(converted, |s| stretched.extend_from_slice(s));
            &stretched
        };
        if self.mixing {
            // The next track's start, over the last one's end.
            let n = audio.len().min(self.tail.len() - self.mixed) & !1;
            let frames = (self.tail.len() / 2).max(1) as f32;
            for (i, pair) in audio[..n].chunks_exact(2).enumerate() {
                let t = ((self.mixed / 2 + i) as f32 / frames).min(1.0) * std::f32::consts::FRAC_PI_2;
                let (fade_out, fade_in) = (t.cos(), t.sin());
                let old = &self.tail[self.mixed + i * 2..self.mixed + i * 2 + 2];
                self.backlog.push(old[0] * fade_out + pair[0] * fade_in);
                self.backlog.push(old[1] * fade_out + pair[1] * fade_in);
            }
            self.mixed += n;
            if self.mixed >= self.tail.len() {
                (self.tail, self.mixed, self.mixing) = (Vec::new(), 0, false);
            }
            self.backlog.extend_from_slice(&audio[n..]);
        } else if self.fading_out() {
            self.tail.extend_from_slice(audio);
        } else {
            // A next track that went away (unqueued): the held end plays as it is.
            self.backlog.append(&mut self.tail);
            self.backlog.extend_from_slice(audio);
        }
    }

    /// Whether the current track is in its last crossfade seconds with a
    /// next track to fade into.
    fn fading_out(&self) -> bool {
        let x = self.crossfade_secs();
        let Some((id, source)) = &self.current else { return false };
        if x <= 0.0 || (self.queued.is_none() && self.opening.is_none()) || !source.info().seekable {
            return false;
        }
        let Some(duration) = source.info().duration.filter(|d| *d >= 3.0 * x) else { return false };
        let t = self.timeline.lock().unwrap();
        let Some(seg) = t.segments.iter().rev().find(|s| s.id == *id) else { return false };
        let frames = self.written + ((self.backlog.len() + self.tail.len()) / 2) as u64;
        duration - seg.at(frames, self.rate as f64) <= x
    }

    /// Moves converted audio into the ring; false while some is left.
    fn drain_backlog(&mut self) -> bool {
        if self.filled() as f32 >= self.rate as f32 * 2.0 * REFILL_SECONDS && self.shared.refilling.swap(false, Ordering::AcqRel) {
            self.shared.underruns.fetch_add(1, Ordering::Relaxed);
        }
        if self.backlog.is_empty() {
            return true;
        }
        let room = self.ring_limit.saturating_sub(self.filled()).min(self.ring.slots()) & !1;
        let n = room.min(self.backlog.len());
        if n > 0 {
            if let Ok(mut chunk) = self.ring.write_chunk_uninit(n) {
                let (a, b) = chunk.as_mut_slices();
                for (dst, src) in a.iter_mut().chain(b.iter_mut()).zip(&self.backlog[..n]) {
                    dst.write(*src);
                }
                unsafe { chunk.commit_all() };
                self.written += (n / 2) as u64;
                self.backlog.drain(..n);
            }
        }
        self.backlog.is_empty()
    }

    fn start_segment(&mut self, id: u64, base: f64, format: Format) {
        let speed = self.speed_of(id, &format) as f64;
        let mut t = self.timeline.lock().unwrap();
        t.end = None;
        t.segments.push_back(Segment { start: self.written, id, base, format, speed });
        // Keep only what the output hasn't passed.
        let read = self.shared.frames_read.load(Ordering::Acquire);
        while t.segments.len() > 1 && t.segments[1].start <= read {
            t.segments.pop_front();
        }
    }

    fn set_state(&mut self, s: State) {
        self.state = s;
        self.shared.paused.store(s != State::Playing, Ordering::Relaxed);
        self.timeline.lock().unwrap().state = Some(s);
    }

    /// Drops everything buffered, waiting for the output to let go of it.
    fn flush(&mut self) {
        self.backlog.clear();
        (self.tail, self.mixed, self.mixing) = (Vec::new(), 0, false);
        self.stretch.reset();
        if let Some((_, r)) = &mut self.resampler {
            r.reset();
        }
        self.shared.flush.store(true, Ordering::Release);
        let start = Instant::now();
        while self.shared.flush.load(Ordering::Acquire) && start.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_millis(1));
        }
        if self.shared.flush.swap(false, Ordering::AcqRel) {
            // The output is gone or stuck: drop what it never took.
            self.shared.refilling.store(false, Ordering::Release);
            self.shared.frames_read.store(self.written, Ordering::Release);
        }
        self.written = self.shared.frames_read.load(Ordering::Acquire).max(self.written);
        self.shared.frames_read.store(self.written, Ordering::Release);
    }

    /// Whether track `id` has less than 20 seconds left to decode.
    fn near_end(&self, id: u64) -> bool {
        let t = self.timeline.lock().unwrap();
        let Some(seg) = t.segments.iter().rev().find(|s| s.id == id) else { return false };
        let Some(duration) = seg.format.duration else { return false };
        let at = seg.at(self.written + (self.tail.len() / 2) as u64, self.rate as f64);
        duration - at < 20.0 + self.crossfade_secs()
    }

    fn open_queued_early(&mut self) {
        let Some((id, input)) = self.queued.take() else { return };
        let (tx, rx) = crossbeam_channel::bounded(1);
        let _ = std::thread::Builder::new().name("gamp-open-next".into()).spawn(move || {
            let _ = tx.send(Source::open(input));
        });
        self.opening = Some((id, rx));
    }

    fn open(&mut self, id: u64, input: Input) -> bool {
        match self.away(move || Source::open(input)) {
            Some(source) => self.opened(id, source),
            None if self.replaced() => false,
            None => self.opened(id, Err(anyhow::anyhow!("couldn't be opened"))),
        }
    }

    fn opened(&mut self, id: u64, source: anyhow::Result<Source>) -> bool {
        match source {
            Ok(mut source) => {
                let start = self.starts.remove(&id).filter(|s| *s > 0.0 && source.info().seekable);
                let mut base = 0.0;
                if let Some(at) = start {
                    let went = self.away(move || {
                        let ok = source.seek(at).is_ok();
                        (ok, source)
                    });
                    let Some((ok, back)) = went else { return false };
                    source = back;
                    if ok {
                        base = at;
                    }
                }
                let format = source.info().clone();
                self.current = Some((id, source));
                self.start_segment(id, base, format);
                true
            }
            Err(e) => {
                let _ = self.events.send(Event::Error { id, message: e.to_string() });
                false
            }
        }
    }

    fn command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Load { id, input, play, speed, start } => {
                self.flush();
                self.speeds.clear();
                self.speeds.insert(id, speed);
                self.starts.clear();
                self.starts.insert(id, start);
                self.current = None;
                self.done.clear();
                self.queued = None;
                self.opening = None;
                *self.timeline.lock().unwrap() = Timeline { state: Some(self.state), ..Default::default() };
                self.announced = None;
                self.wish = None;
                if self.open(id, input) {
                    self.set_state(self.wish.unwrap_or(if play { State::Playing } else { State::Paused }));
                } else if !self.replaced() {
                    self.set_state(State::Stopped);
                }
            }
            Cmd::Unqueue => {
                (self.queued, self.opening) = (None, None);
                // A next track already decoded behind the heard one's end
                // goes too, and playback ends where it would have begun.
                let read = self.shared.frames_read.load(Ordering::Acquire);
                let heard = self.heard();
                let mut t = self.timeline.lock().unwrap();
                if let Some(start) = t.segments.iter().find(|s| s.start > read && Some(s.id) != heard).map(|s| s.start) {
                    t.segments.retain(|s| s.start < start);
                    t.end = Some(start);
                    drop(t);
                    self.current = None;
                    self.done.retain(|(id, _)| Some(*id) == heard);
                }
            }
            Cmd::Queue { id, input, speed, start } => {
                self.speeds.insert(id, speed);
                self.starts.insert(id, start);
                self.opening = None;
                // The old next track already decoding behind the heard one's
                // end: it's dropped, and the heard one picks up from where it is.
                let read = self.shared.frames_read.load(Ordering::Acquire);
                let heard = self.heard();
                let at = {
                    let t = self.timeline.lock().unwrap();
                    let past = t.segments.iter().any(|s| s.start > read && Some(s.id) != heard);
                    let seg = t.segments.iter().take_while(|s| s.start <= read).last();
                    seg.filter(|_| past).map(|s| s.at(read, self.rate as f64))
                };
                if let Some(at) = at {
                    self.back_to_audible();
                    self.opening = None;
                    self.command(Cmd::Seek(at));
                }
                if self.current.is_none() {
                    if self.open(id, input) {
                        self.set_state(State::Playing);
                    }
                } else {
                    self.queued = Some((id, input));
                }
            }
            Cmd::Speed(speed) => {
                // Played again from where it's heard, so the buffered seconds change too.
                let read = self.shared.frames_read.load(Ordering::Acquire);
                let heard = {
                    let t = self.timeline.lock().unwrap();
                    t.segments.iter().take_while(|s| s.start <= read).last().map(|s| (s.id, s.at(read, self.rate as f64)))
                };
                if let Some((id, at)) = heard {
                    self.speeds.insert(id, speed);
                    if self.state != State::Stopped {
                        self.command(Cmd::Seek(at));
                    }
                }
            }
            Cmd::Play => {
                // Decoded to its end, but with seconds still to be heard: it plays on.
                if self.current.is_some() || self.timeline.lock().unwrap().end.is_some() {
                    self.set_state(State::Playing);
                }
            }
            Cmd::Pause => {
                if self.state == State::Playing {
                    self.set_state(State::Paused);
                }
            }
            Cmd::Stop => {
                self.back_to_audible();
                self.flush();
                self.queued = None;
                self.opening = None;
                // Back to the start, ready to play again (a live stream is
                // dropped; it can't rewind).
                let rewound = match self.current.take() {
                    Some((id, mut s)) if s.info().seekable => {
                        let back = self.away(move || s.seek(0.0).is_ok().then_some(s)).flatten();
                        back.map(|s| {
                            let format = s.info().clone();
                            self.current = Some((id, s));
                            (id, format)
                        })
                    }
                    _ => None,
                };
                self.timeline.lock().unwrap().segments.clear();
                match rewound {
                    Some((id, format)) => self.start_segment(id, 0.0, format),
                    None => self.current = None,
                }
                self.announced = None;
                self.set_state(State::Stopped);
            }
            Cmd::Seek(secs) => {
                self.back_to_audible();
                if !self.current.as_ref().is_some_and(|(_, s)| s.info().seekable) {
                    return;
                }
                let Some((id, mut source)) = self.current.take() else { return };
                // It plays on from elsewhere: reaching the old end meanwhile ends nothing.
                self.timeline.lock().unwrap().end = None;
                let target = source.info().duration.map(|d| secs.min(d - 0.05)).unwrap_or(secs).max(0.0);
                let went = self.away(move || {
                    let r = source.seek(target);
                    (r, source)
                });
                let Some((result, source)) = went else { return self.fell_over(id) };
                let format = source.info().clone();
                self.current = Some((id, source));
                // Whatever is queued next stays queued.
                self.flush();
                self.timeline.lock().unwrap().segments.clear();
                match result {
                    Ok(()) => self.start_segment(id, target, format),
                    Err(e) => {
                        let _ = self.events.send(Event::Error { id, message: e.to_string() });
                    }
                }
            }
        }
    }

    /// Seek and Stop are for the track being heard. When the decoder has
    /// already moved on (the heard track's end is still in the ring), that
    /// track becomes the current one again and the next one waits to follow
    /// it from its start, as if just opened.
    fn back_to_audible(&mut self) {
        let heard = self.heard();
        let Some(i) = self.done.iter().position(|(id, _)| Some(*id) == heard) else { return };
        // ponytail: with a track already opening behind them, things stay as they were.
        if self.opening.is_some() {
            return;
        }
        let mut later = self.done.drain(i..).collect::<VecDeque<_>>();
        self.done.clear();
        let heard = later.pop_front();
        let next = later.pop_front().or(std::mem::replace(&mut self.current, heard));
        if let Some((next, mut source)) = next {
            // (`current` is the heard track again: nothing else is lost if this waits.)
            // A live stream can't go back to its start: it's dropped.
            let back = self.away(move || source.seek(0.0).is_ok().then_some(source)).flatten();
            if let Some(source) = back {
                let (tx, rx) = crossbeam_channel::bounded(1);
                let _ = tx.send(Ok(source));
                self.opening = Some((next, rx));
            }
        }
    }

    /// The track the output is playing now.
    fn heard(&self) -> Option<u64> {
        let read = self.shared.frames_read.load(Ordering::Acquire);
        self.timeline.lock().unwrap().segments.iter().take_while(|s| s.start <= read).last().map(|s| s.id)
    }

    fn track_done(&mut self, id: u64) {
        if let Some((_, r)) = &mut self.resampler {
            let mut rest = Vec::new();
            r.flush(|s| rest.extend_from_slice(s));
            r.reset();
            self.route(&rest);
        }
        // Shorter than the crossfade into it: the last track's end stops here too.
        if self.mixing {
            (self.tail, self.mixed, self.mixing) = (Vec::new(), 0, false);
        }
        // ponytail: the stretcher's last few milliseconds are dropped at a track's end.
        self.stretch.reset();
        self.drain_all();
        // Its end is all here: nothing more to wait for.
        self.shared.refilling.store(false, Ordering::Release);
        if let Some(c) = self.current.take() {
            self.done.push_back(c);
            if self.done.len() > 3 {
                self.done.pop_front();
            }
        }
        let oldest = self.done.front().map(|(id, _)| *id).unwrap_or(id);
        self.speeds.retain(|k, _| *k >= oldest);
        // Gapless: the next track's audio follows directly in the ring
        // (crossfading: mixed over the held end).
        let next = if let Some((next, rx)) = self.opening.take() {
            match self.wait(&rx) {
                Some(source) => self.opened(next, source),
                None if self.replaced() => false,
                None => self.opened(next, Err(anyhow::anyhow!("couldn't open the next track"))),
            }
        } else if let Some((next, input)) = self.queued.take() {
            self.open(next, input)
        } else {
            false
        };
        if next {
            self.mixing = !self.tail.is_empty();
            self.mixed = 0;
            return;
        }
        self.backlog.append(&mut self.tail);
        self.drain_all();
        self.timeline.lock().unwrap().end = Some(self.written);
    }

    fn drain_all(&mut self) {
        while !self.drain_backlog() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Sends Started when a track becomes audible, and Finished (and stops)
    /// once the last one has been heard to the end.
    fn announce(&mut self) {
        let read = self.shared.frames_read.load(Ordering::Acquire);
        let (heard, end) = {
            let t = self.timeline.lock().unwrap();
            let heard = t.segments.iter().rev().find(|s| s.start <= read).map(|s| (s.id, s.format.clone()));
            (heard, t.end)
        };
        if let Some((id, format)) = heard {
            if self.announced != Some(id) {
                if let Some(prev) = self.announced {
                    let _ = self.events.send(Event::Finished { id: prev });
                }
                self.announced = Some(id);
                let _ = self.events.send(Event::Started { id, format });
            }
        }
        if let Some(end) = end {
            if read >= end && self.current.is_none() && self.state == State::Playing {
                if let Some(id) = self.announced.take() {
                    let _ = self.events.send(Event::Finished { id });
                }
                let mut t = self.timeline.lock().unwrap();
                t.end = None;
                t.segments.clear();
                drop(t);
                self.set_state(State::Stopped);
                // Anything decoded past the end (an unqueued next track) is dropped.
                self.flush();
            }
        }
    }
}
