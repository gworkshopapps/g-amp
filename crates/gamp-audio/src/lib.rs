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
#[cfg(test)]
mod fade_tests;
#[cfg(test)]
mod long_tests;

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
    /// Load and play, fading over from what is heard in `secs` seconds.
    Fade { id: u64, input: Input, speed: f32, start: f64, secs: f32 },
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
    /// A track asked for with a fade is still opening: what is heard until
    /// then is the one before, and no longer the one to tell about.
    opening: bool,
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
            recent: VecDeque::new(),
            fade: None,
            reading: false,
            given_up: false,
            waiting: false,
            until: None,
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

    /// `load_at` and play, but the track heard now goes on until this one is
    /// ready, and fades into it in `secs` seconds (as long as there's something
    /// to be heard: else it's just loaded).
    pub fn fade_to(&self, input: Input, start: f64, secs: f32) -> u64 {
        *self.queued.lock().unwrap() = None;
        let id = self.id();
        let _ = self.cmd.send(Cmd::Fade { id, input, speed: self.next_speed(), start, secs: secs.clamp(0.0, 12.0) });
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
        if t.opening {
            return Status { state, track: None, position: 0.0, format: None };
        }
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
        self.analysis.lock().unwrap().latest(out, self.shared.waiting.load(Ordering::Relaxed) as usize)
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// A track to fade over to, being opened while the one before plays on.
struct Fade {
    id: u64,
    speed: f32,
    secs: f32,
    ready: Receiver<anyhow::Result<Ready>>,
    /// What came for this track meanwhile (the next one to queue, a seek).
    after: Vec<Cmd>,
    /// It can't be opened, since then.
    failed: Option<Instant>,
}

/// An opened track with its first second, from `base` seconds in.
struct Ready {
    source: Source,
    base: f64,
    first: Vec<f32>,
}

/// Opens `input` at `start` seconds and decodes its first second, so that it
/// can take over at once (runs on a thread of its own).
fn make_ready(input: Input, start: f64) -> anyhow::Result<Ready> {
    let mut source = Source::open(input)?;
    let base = if start > 0.0 && source.info().seekable && source.seek(start).is_ok() { start } else { 0.0 };
    let (mut first, mut chunk) = (Vec::new(), Vec::new());
    while first.len() < source.info().rate as usize * 2 {
        match source.next(&mut chunk) {
            Ok(Some(())) => first.extend_from_slice(&chunk),
            Ok(None) => break,
            // Damaged from the start; further in, the decoder meets it again.
            Err(e) if first.is_empty() => return Err(e),
            Err(_) => break,
        }
    }
    Ok(Ready { source, base, first })
}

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
    /// The track before is decoded to its end, and that one isn't open yet.
    waiting: bool,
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
    /// The last samples written, as many as the ring holds: what is still to
    /// be heard, to be mixed under a track that takes over now.
    recent: VecDeque<f32>,
    fade: Option<Fade>,
    /// The current track is being read (it may go on while another opens).
    reading: bool,
    /// The track being read isn't wanted any more (see `cut_next`).
    given_up: bool,
    /// Reading is given up then.
    until: Option<Instant>,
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
                    // (An arrow key held, on a slow server: only the last jump counts.)
                    if matches!((&cmd, self.pending.front()), (Cmd::Seek(_), Some(Cmd::Seek(_)))) {
                        continue;
                    }
                    self.command(cmd);
                    continue;
                }
                match self.cmds.try_recv() {
                    Ok(cmd) => self.command(cmd),
                    Err(crossbeam_channel::TryRecvError::Empty) => break,
                    Err(crossbeam_channel::TryRecvError::Disconnected) => return,
                }
            }
            if self.fade_ready() {
                self.take_over();
                continue;
            }
            self.announce();
            if self.current.is_none() {
                self.shared.refilling.store(false, Ordering::Release);
            }
            if self.waiting && self.opening.as_ref().is_none_or(|(_, rx)| !rx.is_empty()) {
                self.follow();
                continue;
            }
            if self.state != State::Playing || self.current.is_none() {
                // (The last track's end may still wait for room.)
                if self.state == State::Playing {
                    self.drain_backlog();
                }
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
            let Some((id, read)) = self.read(&mut decoded) else { continue };
            let rate = self.current.as_ref().map_or(self.rate, |(_, s)| s.info().rate);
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

    /// The current track's next piece. None: it was given up (Stop, another track).
    fn read(&mut self, decoded: &mut Vec<f32>) -> Option<(u64, anyhow::Result<Option<()>>)> {
        let (id, mut source) = self.current.take()?;
        let mut into = std::mem::take(decoded);
        (self.reading, self.given_up) = (true, false);
        let read = self.away(move || {
            let r = source.next(&mut into);
            (r, source, into)
        });
        self.reading = false;
        let Some((read, source, into)) = read else {
            if self.fade.is_none() && self.until.is_none() {
                self.fell_over(id);
            }
            return None;
        };
        *decoded = into;
        if self.given_up {
            return None;
        }
        self.current = Some((id, source));
        Some((id, read))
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
        let since = Instant::now();
        while !self.replaced() {
            // Held up reading the track before, with the next one ready.
            if self.until.is_some_and(|t| Instant::now() >= t) || self.reading && since.elapsed() > Duration::from_millis(200) && self.fade_ready() {
                return None;
            }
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
                    // The track being read goes on until that one is ready.
                    Ok(cmd @ Cmd::Fade { secs, .. }) if self.reading && self.can_fade(secs) => {
                        self.pending.clear();
                        self.command(cmd);
                    }
                    Ok(cmd @ (Cmd::Stop | Cmd::Load { .. } | Cmd::Fade { .. })) => {
                        // What was still to be done was for the track before.
                        self.pending.clear();
                        self.pending.push_back(cmd);
                    }
                    Ok(cmd) => self.pending.push_back(cmd),
                    // Gamp is closing.
                    Err(_) => return None,
                },
                default(Duration::from_millis(50)) => {
                    self.drain_backlog();
                    self.announce();
                }
            }
        }
        None
    }

    /// Whether something is heard to fade from.
    fn can_fade(&self, secs: f32) -> bool {
        secs > 0.0 && self.state == State::Playing && self.announced.is_some()
    }

    /// Whether Stop or another track is waiting.
    fn replaced(&self) -> bool {
        self.pending.iter().any(|c| matches!(c, Cmd::Stop | Cmd::Load { .. } | Cmd::Fade { .. }))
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
        // (Only for one that is open: a slow one must not hold back this one's end.)
        if x <= 0.0 || self.opening.as_ref().is_none_or(|(_, rx)| rx.is_empty()) || !source.info().seekable {
            return false;
        }
        let Some(duration) = source.info().duration.filter(|d| *d >= 3.0 * x) else { return false };
        let t = self.timeline.lock().unwrap();
        let Some(seg) = t.segments.iter().rev().find(|s| s.id == *id) else { return false };
        let frames = self.written + ((self.backlog.len() + self.tail.len()) / 2) as u64;
        // (Well past the end it gives: it's longer than it says, and plays on.)
        (-1.0..=x).contains(&(duration - seg.at(frames, self.rate as f64)))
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
                self.recent.extend(&self.backlog[..n]);
                let over = self.recent.len().saturating_sub(self.ring_limit);
                self.recent.drain(..over);
                self.written += (n / 2) as u64;
                self.backlog.drain(..n);
            }
        }
        self.backlog.is_empty()
    }

    fn start_segment(&mut self, id: u64, base: f64, format: Format) {
        let speed = self.speed_of(id, &format) as f64;
        let start = self.converted();
        let mut t = self.timeline.lock().unwrap();
        t.end = None;
        t.segments.push_back(Segment { start, id, base, format, speed });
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
        self.recent.clear();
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
        let stuck = self.shared.flush.swap(false, Ordering::AcqRel);
        self.written = self.shared.frames_read.load(Ordering::Acquire).max(self.written);
        self.shared.frames_read.store(self.written, Ordering::Release);
        if stuck {
            // The output is gone or slow: what it never took isn't to be heard
            // when it's back.
            self.shared.refilling.store(false, Ordering::Release);
            let ring = self.new_ring(self.written);
            self.hand_over(ring, self.written);
        }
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
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Source::open(input)));
            let _ = tx.send(r.unwrap_or_else(|_| Err(anyhow::anyhow!("couldn't be opened"))));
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
                let start = self.starts.get(&id).copied().filter(|s| *s > 0.0 && source.info().seekable);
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
                self.fit_tail(id, &format, base);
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

    /// The held end fades over no more than half of the track that follows (a
    /// jingle can be shorter than the crossfade); the rest of it plays before.
    fn fit_tail(&mut self, id: u64, format: &Format, base: f64) {
        let Some(d) = format.duration else { return };
        let half = (d - base).max(0.0) / 2.0 / f64::from(self.speed_of(id, format).max(0.1));
        let over = self.tail.len().saturating_sub((half * f64::from(self.rate)) as usize * 2);
        self.backlog.extend(self.tail.drain(..over));
    }

    /// What is still to be heard from frame `read` on (empty when it isn't known).
    fn unheard(&self, read: u64) -> Vec<f32> {
        let n = self.written.saturating_sub(read) as usize * 2;
        if n > self.recent.len() {
            return Vec::new();
        }
        self.recent.range(self.recent.len() - n..).chain(&self.backlog).copied().collect()
    }

    /// A fresh ring, holding what is heard from frame `from` on. The output
    /// goes on playing the one before until `hand_over`.
    fn new_ring(&mut self, from: u64) -> rtrb::Consumer<f32> {
        let (ring, new) = rtrb::RingBuffer::new(self.ring_limit + 2);
        self.ring = ring;
        self.written = from;
        self.backlog.clear();
        self.recent.clear();
        new
    }

    fn hand_over(&mut self, ring: rtrb::Consumer<f32>, from: u64) {
        // (First, so that the output has where to leave the one it has.)
        *self.shared.old_ring.lock().unwrap() = None;
        *self.shared.ring.lock().unwrap() = Some((ring, from));
    }

    /// The track asked for with a fade is there, or was waited for in vain.
    fn fade_ready(&self) -> bool {
        self.fade.as_ref().is_some_and(|f| !f.ready.is_empty() || f.failed.is_some_and(|t| t.elapsed() > Duration::from_secs(1)))
    }

    /// When what follows the heard track is being decoded already, that beginning
    /// isn't to be heard: the sound now ends where it would have begun (returned).
    fn cut_next(&mut self) -> Option<u64> {
        let read = self.shared.frames_read.load(Ordering::Acquire);
        let end = self.timeline.lock().unwrap().segments.iter().map(|s| s.start).find(|s| *s > read)?;
        let mut rest = self.unheard(read);
        rest.truncate((end - read) as usize * 2);
        let soft = (self.rate as usize / 30).min(rest.len() / 2);
        let from = rest.len() - soft * 2;
        for (i, s) in rest[from..].iter_mut().enumerate() {
            *s *= 1.0 - (i / 2) as f32 / soft as f32;
        }
        self.current = None;
        self.given_up = true;
        (self.tail, self.mixed, self.mixing) = (Vec::new(), 0, false);
        let ring = self.new_ring(read);
        self.backlog = rest;
        self.drain_backlog();
        self.hand_over(ring, read);
        self.timeline.lock().unwrap().segments.retain(|s| s.start < end);
        Some(end)
    }

    /// Opens `input` while what is heard now plays on.
    fn begin_fade(&mut self, id: u64, input: Input, speed: f32, start: f64, secs: f32) {
        // What was to follow is off. (An end held back for it plays as it is.)
        (self.queued, self.opening) = (None, None);
        if self.waiting {
            self.end_here();
        }
        if !self.mixing {
            self.backlog.append(&mut self.tail);
        }
        self.cut_next();
        let (tx, ready) = crossbeam_channel::bounded(1);
        let _ = std::thread::Builder::new().name("gamp-open-fade".into()).spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make_ready(input, start)));
            let _ = tx.send(r.unwrap_or_else(|_| Err(anyhow::anyhow!("couldn't be opened"))));
        });
        self.fade = Some(Fade { id, speed, secs, ready, after: Vec::new(), failed: None });
        self.timeline.lock().unwrap().opening = true;
    }

    /// The new track takes over: its start mixed over what is still to be
    /// heard of the one before, from the very sample the output is at.
    fn take_over(&mut self) {
        let Some(mut fade) = self.fade.take() else { return };
        let Ready { source, base, first } = match fade.ready.try_recv() {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                // Gamp mostly tries another one now: the music goes on meanwhile.
                let _ = self.events.send(Event::Error { id: fade.id, message: e.to_string() });
                fade.failed = Some(Instant::now());
                self.fade = Some(fade);
                return;
            }
            Err(_) => {
                self.flush();
                self.current = None;
                self.done.clear();
                *self.timeline.lock().unwrap() = Timeline::default();
                self.announced = None;
                return self.set_state(State::Stopped);
            }
        };
        let format = source.info().clone();
        // No longer than half the new track.
        let left = format.duration.map_or(f64::MAX, |d| (d - base).max(0.0) / 2.0 / fade.speed.max(0.1) as f64);
        let frames = ((fade.secs as f64).min(left) * self.rate as f64) as u64;
        let mut old = Vec::new();
        if self.state == State::Playing {
            // The ring holds five seconds; for a longer fade, some more is decoded
            // (not waited for: then it's shorter).
            self.until = Some(Instant::now() + Duration::from_millis(500));
            let mut decoded = Vec::new();
            loop {
                let to_come = self.written.saturating_sub(self.shared.frames_read.load(Ordering::Acquire)) + (self.backlog.len() / 2) as u64;
                // (A little more: it's being played.)
                if to_come >= frames + self.rate as u64 / 5 || self.until.is_some_and(|t| Instant::now() >= t) || self.replaced() {
                    break;
                }
                let Some((_, Ok(Some(())))) = self.read(&mut decoded) else { break };
                let rate = self.current.as_ref().map_or(self.rate, |(_, s)| s.info().rate);
                self.convert(rate, &decoded);
            }
            self.until = None;
        }
        if self.replaced() {
            // Stop, or yet another track: that comes first.
            return;
        }
        let from = self.shared.frames_read.load(Ordering::Acquire);
        if self.state == State::Playing {
            old = self.unheard(from);
            old.truncate(frames as usize * 2);
        }
        let ring = self.new_ring(from);
        self.resampler = None;
        self.stretch.reset();
        self.speeds.retain(|k, _| *k > fade.id);
        self.speeds.insert(fade.id, fade.speed);
        self.starts.retain(|k, _| *k > fade.id);
        (self.queued, self.opening) = (None, None);
        self.waiting = false;
        self.done.clear();
        (self.mixing, self.mixed, self.tail) = (!old.is_empty(), 0, old);
        let rate = format.rate;
        self.current = Some((fade.id, source));
        self.convert(rate, &first);
        // (Its place is where its first sample is, not where the ring is filled to.)
        let speed = self.speed_of(fade.id, &format) as f64;
        *self.timeline.lock().unwrap() =
            Timeline { segments: [Segment { start: from, id: fade.id, base, format, speed }].into(), end: None, state: Some(self.state), opening: false };
        self.announced = None;
        self.hand_over(ring, from);
        // It's heard from now on: Next, already waiting, fades from it too.
        self.announce();
        for cmd in fade.after.into_iter().rev() {
            self.pending.push_front(cmd);
        }
    }

    fn command(&mut self, cmd: Cmd) {
        // For the track that is opening, not the one still heard.
        if let (Some(f), Cmd::Queue { .. } | Cmd::Unqueue | Cmd::Seek(_) | Cmd::Speed(_)) = (&mut self.fade, &cmd) {
            f.after.push(cmd);
            return;
        }
        match cmd {
            Cmd::Fade { id, input, speed, start, secs } => {
                // Nothing heard to fade from: just another track.
                if !self.can_fade(secs) {
                    return self.command(Cmd::Load { id, input, play: true, speed, start });
                }
                self.begin_fade(id, input, speed, start, secs);
            }
            Cmd::Load { id, input, play, speed, start } => {
                self.fade = None;
                self.waiting = false;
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
                if self.waiting {
                    return self.end_here();
                }
                let heard = self.heard();
                // Its start may be mixed over the heard one's last seconds: those
                // are decoded again, to be heard to the end.
                // (Not in a stream that can't go back.)
                let back = self.crossfade_secs() > 0.0 && self.done.iter().any(|(id, s)| Some(*id) == heard && s.info().seekable);
                if let Some(at) = self.next_behind().filter(|_| back) {
                    self.cut_next(); // at once: going back may take a slow server some time
                    self.back_to_audible();
                    self.opening = None;
                    return self.command(Cmd::Seek(at));
                }
                // A next track already decoded behind the heard one's end
                // goes too, and playback ends where it would have begun.
                if let Some(end) = self.cut_next() {
                    self.timeline.lock().unwrap().end = Some(end);
                    self.done.retain(|(id, _)| Some(*id) == heard);
                }
            }
            Cmd::Queue { id, input, speed, start } => {
                self.speeds.insert(id, speed);
                self.starts.insert(id, start);
                self.opening = None;
                // The old next track already decoding behind the heard one's
                // end: it's dropped, and the heard one picks up from where it is.
                self.waiting = false;
                if let Some(at) = self.next_behind() {
                    self.back_to_audible();
                    self.opening = None;
                    self.command(Cmd::Seek(at));
                }
                if self.current.is_none() {
                    if self.open(id, input) && self.state != State::Paused {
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
                if self.current.is_some() || self.waiting || self.timeline.lock().unwrap().end.is_some() {
                    self.set_state(State::Playing);
                }
            }
            Cmd::Pause => {
                if self.state == State::Playing {
                    self.set_state(State::Paused);
                }
            }
            Cmd::Stop => {
                if self.fade.take().is_some() {
                    // The track meant isn't open yet: there is nothing to go back to.
                    self.current = None;
                    self.done.clear();
                    self.timeline.lock().unwrap().opening = false;
                }
                self.back_to_audible();
                self.waiting = false;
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
                let went_back = self.back_to_audible();
                if !self.current.as_ref().is_some_and(|(_, s)| s.info().seekable) {
                    return;
                }
                let Some((id, mut source)) = self.current.take() else { return };
                // It plays on from elsewhere: reaching the old end meanwhile ends nothing.
                let end = self.timeline.lock().unwrap().end.take();
                let target = source.info().duration.map(|d| secs.min(d - 0.05)).unwrap_or(secs).max(0.0);
                let went = self.away(move || {
                    let r = source.seek(target);
                    (r, source)
                });
                let Some((result, source)) = went else { return self.fell_over(id) };
                let format = source.info().clone();
                self.current = Some((id, source));
                if let Err(e) = result {
                    // (A far seek in a stream while the network is away.)
                    log::warn!("couldn't go to {target:.1} s: {e}");
                    if !went_back {
                        // It plays on as if nothing had been asked.
                        self.timeline.lock().unwrap().end = end;
                        return;
                    }
                }
                // Whatever is queued next stays queued.
                self.flush();
                self.timeline.lock().unwrap().segments.clear();
                self.start_segment(id, target, format);
            }
        }
    }

    /// Seek and Stop are for the track being heard. When the decoder has
    /// already moved on (the heard track's end is still in the ring), that
    /// track becomes the current one again and the next one waits to follow
    /// it from its start, as if just opened.
    /// Whether it had moved on.
    fn back_to_audible(&mut self) -> bool {
        let heard = self.heard();
        let Some(i) = self.done.iter().position(|(id, _)| Some(*id) == heard) else { return false };
        if self.waiting {
            // The next one is still opening, and still follows.
            self.waiting = false;
            self.current = self.done.drain(i..).next();
            self.done.clear();
            return true;
        }
        // ponytail: with a track already opening behind them, things stay as they were.
        if self.opening.is_some() {
            return false;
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
        true
    }

    /// When another track is decoding already behind the end of the heard one:
    /// the place in the heard one.
    fn next_behind(&self) -> Option<f64> {
        let read = self.shared.frames_read.load(Ordering::Acquire);
        let heard = self.heard();
        let t = self.timeline.lock().unwrap();
        let past = t.segments.iter().any(|s| s.start > read && Some(s.id) != heard);
        let seg = t.segments.iter().take_while(|s| s.start <= read).last();
        seg.filter(|_| past).map(|s| s.at(read, self.rate as f64))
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
        // Shorter than it said: the last track's end stops here too.
        if self.mixing {
            (self.tail, self.mixed, self.mixing) = (Vec::new(), 0, false);
        }
        // ponytail: the stretcher's last few milliseconds are dropped at a track's end.
        self.stretch.reset();
        self.drain_backlog();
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
        self.open_queued_early();
        self.waiting = true;
        let ready = self.opening.as_ref().is_none_or(|(_, rx)| {
            // (A file of this computer is there in a moment; the ring plays on.)
            let since = Instant::now();
            while rx.is_empty() && since.elapsed() < Duration::from_millis(100) {
                std::thread::sleep(Duration::from_millis(1));
            }
            !rx.is_empty()
        });
        if ready {
            return self.follow();
        }
        // It takes its time (a slow server): the controls answer meanwhile, see `run`.
        self.backlog.append(&mut self.tail);
        self.drain_backlog();
    }

    /// The next track follows the one that ended, or that was the last.
    fn follow(&mut self) {
        self.waiting = false;
        let next = match self.opening.take() {
            Some((next, rx)) => self.opened(next, rx.try_recv().unwrap_or_else(|_| Err(anyhow::anyhow!("couldn't open the next track")))),
            None => false,
        };
        if next {
            self.mixing = !self.tail.is_empty();
            self.mixed = 0;
            return;
        }
        self.end_here();
    }

    /// Nothing follows: it ends with what is converted so far.
    fn end_here(&mut self) {
        self.waiting = false;
        self.backlog.append(&mut self.tail);
        self.drain_backlog();
        let end = self.converted();
        self.timeline.lock().unwrap().end = Some(end);
    }

    /// Where the next converted sample goes: after what still waits for room in the ring.
    fn converted(&self) -> u64 {
        self.written + (self.backlog.len() / 2) as u64
    }

    /// Sends Started when a track becomes audible, and Finished (and stops)
    /// once the last one has been heard to the end.
    fn announce(&mut self) {
        // What is heard, or ends, isn't the track any more.
        if self.fade.is_some() {
            return;
        }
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

#[cfg(test)]
mod round2_tests;
#[cfg(test)]
mod waiting_tests;
#[cfg(test)]
mod seek_tests;
