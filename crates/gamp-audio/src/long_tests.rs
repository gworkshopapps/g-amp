//! What must not happen in rare moments, heard in every sample the output takes.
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
        let v = ((std::f32::consts::TAU * freq * i as f32 / RATE).sin() * 10000.0) as i16;
        b.extend(v.to_le_bytes());
        b.extend(v.to_le_bytes());
    }
    b
}

fn file(freq: f32, secs: f32) -> Input {
    Input::Media { source: Box::new(std::io::Cursor::new(wav(freq, secs))), ext: Some("wav".into()), duration: None, fragmented: false, start: 0.0, reopen: None }
}

/// PCM whose chunk number `stall` comes `wait` late.
fn stalling(freq: f32, secs: f32, stall: usize, wait: Duration) -> Input {
    let (_never, go) = crossbeam_channel::bounded(1);
    held(freq, secs, stall, wait, go)
}

/// The same, or until told (when the teller is kept).
fn held(freq: f32, secs: f32, stall: usize, wait: Duration, go: Receiver<()>) -> Input {
    let (tx, chunks) = crossbeam_channel::bounded(2);
    std::thread::spawn(move || {
        for c in 0..(secs * 10.0) as usize {
            if c == stall {
                if wait.is_zero() { let _ = go.recv(); } else { std::thread::sleep(wait); }
            }
            let v = (c * 4800..(c + 1) * 4800).map(|i| (std::f32::consts::TAU * freq * i as f32 / RATE).sin() * 0.3);
            if tx.send(v.flat_map(|s| [s, s]).collect()).is_err() {
                return;
            }
        }
    });
    Input::Pcm { rate: 48000, channels: 2, duration: Some(secs as f64), chunks, seek: None }
}

fn until(p: &Player, what: &str, secs: u64, done: impl Fn(&Status) -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !done(&p.status()) {
        assert!(Instant::now() < end, "{what}: {:?}", p.status());
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn level(x: &[f32], freq: f32) -> f32 {
    let (mut c, mut s) = (0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        let a = std::f32::consts::TAU * freq * i as f32 / RATE;
        (c, s) = (c + v * a.cos(), s + v * a.sin());
    }
    2.0 * (c * c + s * s).sqrt() / x.len() as f32
}

/// Seconds of `freq` in what was heard.
fn seconds_of(p: &Player, freq: f32) -> f32 {
    p.shared.heard.lock().unwrap().chunks_exact(4800).filter(|w| level(w, freq) > 0.1).count() as f32 / 10.0
}

/// A song that can't be opened, said when `fail` is told so.
fn failing() -> (Input, Sender<()>) {
    let (tell, told) = crossbeam_channel::bounded(1);
    (Input::Later(Box::new(move || { let _ = told.recv(); anyhow::bail!("gone") })), tell)
}

/// Crossfade on, the next song can't be opened, Pause pressed meanwhile: Play goes on.
#[test]
fn paused_while_the_next_one_fails_play_still_answers() {
    let p = Player::new(OutputKind::Null).unwrap();
    p.set_crossfade(3.0);
    let a = p.load(file(300.0, 12.0), true);
    let (next, fail) = failing();
    p.queue(next);
    // Read to its end 7 s in; from there the next one is waited for.
    until(&p, "7.6 s in", 90, |s| s.track == Some(a) && s.position > 7.6);
    p.pause();
    until(&p, "paused", 5, |s| s.state == State::Paused);
    fail.send(()).unwrap();
    assert!(std::iter::from_fn(|| p.events().recv_timeout(Duration::from_secs(20)).ok()).any(|e| matches!(e, Event::Error { .. })));
    std::thread::sleep(Duration::from_millis(200));
    p.play();
    std::thread::sleep(Duration::from_secs(3));
    let played = p.status();
    p.stop();
    let b = p.load(file(500.0, 5.0), true);
    std::thread::sleep(Duration::from_secs(5));
    let other = p.status();
    println!("3 s after Play: {:?} at {:.2}; 5 s after Stop and another song: {:?}, track {:?} (wanted {b})", played.state, played.position, other.state, other.track);
    assert_eq!(played.state, State::Playing);
}

/// The same without the pause: how much still plays before Stop is obeyed.
#[test]
fn stop_answers_while_a_held_back_end_drains() {
    let p = Player::new(OutputKind::Null).unwrap();
    p.set_crossfade(10.0);
    let (next, fail) = failing();
    let a = p.load(file(300.0, 31.0), true);
    p.seek(15.0);
    p.queue(next);
    until(&p, "playing", 60, |s| s.track == Some(a) && s.position > 16.2);
    fail.send(()).unwrap();
    assert!(std::iter::from_fn(|| p.events().recv_timeout(Duration::from_secs(20)).ok()).any(|e| matches!(e, Event::Error { .. })));
    std::thread::sleep(Duration::from_millis(100));
    // (Counted in what comes out: the time shown runs ahead for a moment while the ring is emptied.)
    let heard = || p.shared.heard.lock().unwrap().len() as f32 / RATE;
    let (from, since) = (heard(), Instant::now());
    p.stop();
    while p.status().state != State::Stopped && since.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(300));
    let more = heard() - from;
    println!("{more:.1} s of music after Stop was pressed, stopped after {:.1?}", since.elapsed());
    assert!(more < 0.5 && since.elapsed() < Duration::from_secs(5), "{more:.1} s of music after Stop");
}

/// "Stop after this track" on and off again in a song's last seconds.
#[test]
fn unqueue_then_queue_near_the_end_plays_the_next_once() {
    let p = Player::new(OutputKind::Null).unwrap();
    let a = p.load(file(300.0, 4.0), true);
    p.queue(file(700.0, 60.0));
    until(&p, "2 s in", 30, |s| s.track == Some(a) && s.position > 2.0);
    p.unqueue();
    std::thread::sleep(Duration::from_millis(100));
    let c = p.queue(file(1100.0, 60.0));
    until(&p, "the new next", 60, |s| s.track == Some(c) && s.position > 0.5);
    let wrong = seconds_of(&p, 700.0);
    println!("{wrong:.1} s of the song taken off the queue were heard");
    assert!(wrong < 0.2, "{wrong:.1} s of the song taken off");
}

/// Paused in the last song's last seconds, a song added to the list: still paused.
#[test]
fn queueing_while_paused_near_the_end_stays_paused() {
    let p = Player::new(OutputKind::Null).unwrap();
    let a = p.load(file(300.0, 4.0), true);
    until(&p, "1 s in", 30, |s| s.track == Some(a) && s.position > 1.0);
    p.pause();
    until(&p, "paused", 5, |s| s.state == State::Paused);
    p.queue(file(700.0, 60.0));
    std::thread::sleep(Duration::from_millis(500));
    println!("{:?}", p.status().state);
    assert_eq!(p.status().state, State::Paused);
}

/// A far seek on a stream that can't be opened there (the network): the song and its place stay known.
#[test]
fn a_seek_that_fails_keeps_the_song() {
    let p = Player::new(OutputKind::Null).unwrap();
    let input = Input::Media {
        source: Box::new(std::io::Cursor::new(wav(300.0, 60.0))), ext: Some("wav".into()), duration: None, fragmented: false, start: 0.0,
        reopen: Some(Arc::new(|_| anyhow::bail!("no network"))),
    };
    let a = p.load(input, true);
    until(&p, "1 s in", 30, |s| s.track == Some(a) && s.position > 1.0);
    p.seek(30.0);
    std::thread::sleep(Duration::from_secs(3));
    p.shared.heard.lock().unwrap().clear();
    std::thread::sleep(Duration::from_secs(1));
    let s = p.status();
    println!("{:?} track {:?} at {:.2}, {:.1} s of it heard in the last second", s.state, s.track, s.position, seconds_of(&p, 300.0));
    assert_eq!(s.track, Some(a));
}

/// Pause and Next in the same moment, while the song before is held up.
#[test]
fn next_with_a_fade_while_paused_and_held_up() {
    let p = Player::new(OutputKind::Null).unwrap();
    let a = p.load(stalling(300.0, 60.0, 20, Duration::from_secs(6)), true);
    until(&p, "1 s in", 30, |s| s.track == Some(a) && s.position > 1.0);
    p.pause();
    std::thread::sleep(Duration::from_millis(150));
    let b = p.fade_to(file(700.0, 60.0), 0.0, 1.0);
    std::thread::sleep(Duration::from_secs(3));
    let soon = p.status();
    std::thread::sleep(Duration::from_secs(6));
    p.shared.heard.lock().unwrap().clear();
    std::thread::sleep(Duration::from_secs(2));
    println!("after 3 s: {:?} (wanted {b}); after 11 s: {:?}; heard in 2 s: {:.1} s of the old song, {:.1} s of the new", soon.track, p.status().track, seconds_of(&p, 300.0), seconds_of(&p, 700.0));
    assert!(soon.track == Some(b) && seconds_of(&p, 300.0) < 0.1);
}

/// Next in a song's last seconds, with the one lined up behind it held up by the network.
#[test]
fn next_near_the_end_does_not_play_the_one_lined_up() {
    let p = Player::new(OutputKind::Null).unwrap();
    let a = p.load(file(300.0, 3.0), true);
    let (tell, go) = crossbeam_channel::bounded(1);
    p.queue(held(700.0, 60.0, 2, Duration::ZERO, go));
    until(&p, "1.5 s in", 30, |s| s.track == Some(a) && s.position > 1.5);
    let c = p.fade_to(Input::Later(Box::new(|| { std::thread::sleep(Duration::from_secs(15)); Ok(file(1100.0, 60.0)) })), 0.0, 1.0);
    std::thread::sleep(Duration::from_millis(150));
    tell.send(()).unwrap();
    until(&p, "the one asked for", 60, |s| s.track == Some(c) && s.position > 1.5);
    let wrong = seconds_of(&p, 700.0);
    println!("{wrong:.1} s of the song that was lined up were heard");
    assert!(wrong < 0.2, "{wrong:.1} s");
}

/// The sound device takes a second (Bluetooth waking, a device change) just as another song is picked.
#[test]
fn a_slow_device_does_not_play_the_old_song_under_the_new_name() {
    let p = Player::new(OutputKind::Null).unwrap();
    let a = p.load(file(300.0, 60.0), true);
    until(&p, "1 s in", 30, |s| s.track == Some(a) && s.position > 1.0);
    let held = p.shared.heard.lock().unwrap(); // the output's callback stands still
    let b = p.load(file(700.0, 9.0), true);
    std::thread::sleep(Duration::from_secs(1));
    drop(held);
    p.shared.heard.lock().unwrap().clear();
    until(&p, "the new one", 30, |s| s.track == Some(b) && s.position > 3.0);
    let (old, new) = (seconds_of(&p, 300.0), seconds_of(&p, 700.0));
    println!("shown: the new song at {:.1} s; heard: {old:.1} s of the old one, {new:.1} s of the new", p.status().position);
    until(&p, "the end", 90, |s| s.state == State::Stopped);
    let new = seconds_of(&p, 700.0);
    println!("of the new song's 9 s, {new:.1} were heard before it counted as finished");
    assert!(old < 0.3, "{old:.1} s of the old song");
}
