//! The controls while the next song opens, and at a crossfade (December 31, 2026).
use super::*;

const RATE: f32 = 48000.0;

fn wav(freq: f32, secs: f32) -> Vec<u8> {
    let n = (secs * RATE) as u32;
    let mut b = b"RIFF".to_vec();
    b.extend((36 + n * 4).to_le_bytes());
    b.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    b.extend(48000u32.to_le_bytes());
    b.extend((48000u32 * 4).to_le_bytes());
    b.extend(b"\x04\0\x10\0data");
    b.extend((n * 4).to_le_bytes());
    for i in 0..n {
        let v = ((std::f32::consts::TAU * freq * i as f32 / RATE).sin() * 0.3 * 32767.0) as i16;
        b.extend(v.to_le_bytes());
        b.extend(v.to_le_bytes());
    }
    b
}

fn media(source: Box<dyn symphonia::core::io::MediaSource>) -> Input {
    Input::Media { source, ext: Some("wav".into()), duration: None, fragmented: false, start: 0.0, reopen: None }
}

fn file(freq: f32, secs: f32) -> Input {
    media(Box::new(std::io::Cursor::new(wav(freq, secs))))
}

/// Opens when told to (or never).
fn told(freq: f32, secs: f32) -> (crossbeam_channel::Sender<()>, Input) {
    let (tell, told) = crossbeam_channel::bounded::<()>(1);
    (tell, Input::Later(Box::new(move || {
        told.recv()?;
        Ok(file(freq, secs))
    })))
}

fn until(p: &Player, what: &str, done: impl Fn(&Status) -> bool) {
    let end = Instant::now() + Duration::from_secs(300);
    while !done(&p.status()) {
        assert!(Instant::now() < end, "{what}: {:?}", p.status());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `secs` of music on another player: a clock that slows down as this one does.
fn meanwhile(secs: f32) {
    let c = Player::new(OutputKind::Null).unwrap();
    c.load(file(500.0, secs), true);
    until(&c, "the clock starts", |s| s.state == State::Playing);
    until(&c, "the clock ends", |s| s.state == State::Stopped);
}

fn heard(p: &Player) -> Vec<f32> {
    p.shared.heard.lock().unwrap().clone()
}

fn seconds_of(p: &Player, freq: f32) -> f32 {
    let level = |x: &[f32]| {
        let (mut c, mut s) = (0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let a = std::f32::consts::TAU * freq * i as f32 / RATE;
            (c, s) = (c + v * a.cos(), s + v * a.sin());
        }
        2.0 * (c * c + s * s).sqrt() / x.len() as f32
    };
    heard(p).chunks_exact(4800).filter(|w| level(w) > 0.1).count() as f32 / 10.0
}

/// "Stop after this track", crossfade on, a stream that can't be moved in.
#[test]
fn stop_after_on_a_stream_that_cant_seek() {
    let p = Player::new(OutputKind::Null).unwrap();
    p.set_crossfade(5.0);
    let a = p.load(Input::stream(std::io::Cursor::new(wav(300.0, 20.0)), Some("wav".into())), true);
    p.queue(file(700.0, 60.0));
    until(&p, "17 s in", |s| s.track == Some(a) && s.position > 17.0);
    assert!(!p.status().format.unwrap().seekable);
    p.unqueue();
    until(&p, "the end", |s| s.state == State::Stopped);
    let (one, two) = (seconds_of(&p, 300.0), seconds_of(&p, 700.0));
    assert_eq!(two, 0.0, "s of the next song heard, after {one:.1} s of a song of 20 s");
}

/// A network song: going to another place in it takes some seconds.
struct Slow(std::io::Cursor<Vec<u8>>, Arc<std::sync::atomic::AtomicBool>);
// (As long as the flag is up; two minutes at most.)
impl std::io::Read for Slow {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(b)
    }
}
impl std::io::Seek for Slow {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        let since = Instant::now();
        while self.1.load(Ordering::Acquire) && since.elapsed().as_secs() < 120 {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.0.seek(to)
    }
}
impl symphonia::core::io::MediaSource for Slow {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.0.get_ref().len() as u64)
    }
}

/// The same with a song from a slow server.
#[test]
fn stop_after_on_a_slow_stream() {
    let p = Player::new(OutputKind::Null).unwrap();
    p.set_crossfade(5.0);
    let slow = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let a = p.load(media(Box::new(Slow(std::io::Cursor::new(wav(300.0, 20.0)), slow.clone()))), true);
    p.queue(file(700.0, 60.0));
    until(&p, "12 s in", |s| s.track == Some(a) && s.position > 12.0);
    slow.store(true, Ordering::Release);
    p.unqueue();
    // The server answers when the song is heard to where the next one began.
    until(&p, "4 s later", |s| s.state == State::Stopped || s.position > 14.9 || s.track != Some(a) && s.position > 1.6);
    slow.store(false, Ordering::Release);
    until(&p, "the end", |s| s.state == State::Stopped);
    let (one, two) = (seconds_of(&p, 300.0), seconds_of(&p, 700.0));
    assert_eq!(two, 0.0, "s of the next song heard, and {one:.1} s of a song of 20 s");
}

/// Pause while the next one opens, which comes meanwhile; then Play.
#[test]
fn pause_and_play_while_waiting() {
    let p = Player::new(OutputKind::Null).unwrap();
    let a = p.load(file(300.0, 9.0), true);
    let (tell, next) = told(700.0, 9.0);
    let b = p.queue(next);
    until(&p, "7 s in", |s| s.position > 7.0);
    p.pause();
    meanwhile(1.0);
    tell.send(()).unwrap();
    meanwhile(4.0);
    let s = p.status();
    assert_eq!((s.state, s.track), (State::Paused, Some(a)));
    p.play();
    until(&p, "the next", |s| s.track == Some(b) && s.position > 2.0);
    let x = heard(&p);
    let start = x.iter().position(|v| *v != 0.0).unwrap();
    let end = x.iter().rposition(|v| *v != 0.0).unwrap();
    let gap = x[start..end].split(|v| *v != 0.0).map(<[f32]>::len).max().unwrap();
    assert!((8.8..=9.1).contains(&seconds_of(&p, 300.0)) && gap < 480, "{} s of 9, the longest gap {gap} samples", seconds_of(&p, 300.0));
}

/// Stop, then Play, while the next one opens.
#[test]
fn stop_speed_and_fade_while_waiting() {
    let p = Player::new(OutputKind::Null).unwrap();
    let a = p.load(file(300.0, 9.0), true);
    let (_t, next) = told(700.0, 9.0);
    p.queue(next);
    until(&p, "6 s in", |s| s.position > 6.0);
    p.set_speed(2.0);
    until(&p, "faster", |s| s.track == Some(a) && s.position > 8.0);
    p.stop();
    until(&p, "stopped", |s| s.state == State::Stopped);
    p.play();
    until(&p, "from its start", |s| s.state == State::Playing && s.position < 3.0 && s.track == Some(a));
    let (_t, next) = told(700.0, 9.0);
    p.queue(next);
    until(&p, "7 s in again", |s| s.position > 7.0);
    let c = p.fade_to(file(500.0, 9.0), 0.0, 2.0);
    until(&p, "faded", |s| s.track == Some(c) && s.position > 3.0);
    until(&p, "the end", |s| s.state == State::Stopped);
}
