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
/// The same, or until told (when the teller is kept).
fn until(p: &Player, what: &str, secs: u64, done: impl Fn(&Status) -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !done(&p.status()) {
        assert!(Instant::now() < end, "{what}: {:?}", p.status());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Seconds of `freq` in what was heard.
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
    // Read to its end 4 s in; from there the last 3 s are held back.
    until(&p, "4.5 s in", 60, |s| s.track == Some(a) && s.position > 4.5);
    p.pause();
    until(&p, "paused", 5, |s| s.state == State::Paused);
    fail.send(()).unwrap();
    assert!(p.events().iter().any(|e| matches!(e, Event::Error { .. })));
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
    assert!(p.events().iter().any(|e| matches!(e, Event::Error { .. })));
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
