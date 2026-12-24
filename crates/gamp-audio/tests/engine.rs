//! The whole engine, through the silent output.

use std::time::{Duration, Instant};

use gamp_audio::{Event, Input, OutputKind, Player, State};

/// A WAV tone of `secs` seconds at `rate`.
fn tone(path: &std::path::Path, secs: f32, rate: u32, freq: f32) {
    let frames = (secs * rate as f32) as u32;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + frames * 4).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(frames * 4).to_le_bytes());
    for i in 0..frames {
        let v = ((std::f32::consts::TAU * freq * i as f32 / rate as f32).sin() * 12000.0) as i16;
        b.extend_from_slice(&v.to_le_bytes());
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

fn wait_for(p: &Player, secs: f32, mut want: impl FnMut(&Event) -> bool) -> Event {
    let deadline = Instant::now() + Duration::from_secs_f32(secs);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match p.events().recv_timeout(left) {
            Ok(e) if want(&e) => return e,
            Ok(_) => {}
            Err(_) => panic!("timed out waiting for an event"),
        }
    }
}

#[test]
fn plays_seeks_and_continues_gaplessly() {
    let dir = std::env::temp_dir().join(format!("gamp-audio-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.wav");
    let b = dir.join("b.wav");
    tone(&a, 3.0, 44100, 440.0);
    tone(&b, 1.0, 22050, 880.0);

    let p = Player::new(OutputKind::Null).unwrap();
    let first = p.load(Input::file(&a).unwrap(), true);
    let e = wait_for(&p, 15.0, |e| matches!(e, Event::Started { .. }));
    match e {
        Event::Started { id, format } => {
            assert_eq!(id, first);
            assert_eq!(format.rate, 44100);
            assert!((format.duration.unwrap() - 3.0).abs() < 0.01);
            assert!(format.seekable);
        }
        _ => unreachable!(),
    }
    std::thread::sleep(Duration::from_millis(400));
    let s = p.status();
    assert_eq!(s.state, State::Playing);
    // Moving forward (busy CI machines run the silent output slowly).
    assert!(s.position > 0.02 && s.position < 1.5, "{}", s.position);

    // The visualizers hear the tone.
    let mut wave = vec![0f32; 512];
    p.waveform(&mut wave);
    assert!(wave.iter().any(|v| v.abs() > 0.1));

    // Seek near the end; position follows.
    p.seek(2.5);
    // A busy CI machine can take a moment to land the seek.
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while p.status().position < 2.5 && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    let s = p.status();
    assert!(s.position >= 2.5 && s.position < 3.0, "{}", s.position);

    // Queue the next one: it starts with no gap, at its own rate.
    let second = p.queue(Input::file(&b).unwrap());
    let e = wait_for(&p, 15.0, |e| matches!(e, Event::Started { .. }));
    assert!(matches!(e, Event::Started { id, .. } if id == second));
    // Then everything ends.
    wait_for(&p, 15.0, |e| matches!(e, Event::Finished { id } if *id == second));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(p.status().state, State::Stopped);

    // Pause holds the position.
    p.load(Input::file(&a).unwrap(), true);
    std::thread::sleep(Duration::from_millis(300));
    p.pause();
    std::thread::sleep(Duration::from_millis(100));
    let at = p.status().position;
    std::thread::sleep(Duration::from_millis(300));
    assert!((p.status().position - at).abs() < 0.02);
    assert_eq!(p.status().state, State::Paused);

    // A file that isn't audio is reported, not a crash.
    let junk = dir.join("junk.mp3");
    std::fs::write(&junk, b"not audio at all").unwrap();
    p.load(Input::file(&junk).unwrap(), true);
    wait_for(&p, 15.0, |e| matches!(e, Event::Error { .. }));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Seconds of audio sit between the decoder and the speakers, so the next
/// track is already decoding while this one's end plays: seek and "stop
/// after this track" still act on the one being heard.
#[test]
fn seek_and_unqueue_act_on_the_heard_track() {
    let dir = std::env::temp_dir().join(format!("gamp-audio-heard-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    tone(&a, 2.0, 44100, 440.0);
    tone(&b, 2.0, 44100, 880.0);

    let p = Player::new(OutputKind::Null).unwrap();
    let first = p.load(Input::file(&a).unwrap(), true);
    let second = p.queue(Input::file(&b).unwrap());
    wait_for(&p, 15.0, |e| matches!(e, Event::Started { id, .. } if *id == first));
    std::thread::sleep(Duration::from_millis(300));

    p.seek(1.0);
    let until = Instant::now() + Duration::from_secs(5);
    while p.status().position < 1.0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    let s = p.status();
    assert_eq!(s.track, Some(first));
    assert!(s.position >= 1.0 && s.position < 1.6, "{}", s.position);

    // A different next track replaces the one already decoding.
    let _ = second;
    let other = p.queue(Input::file(&a).unwrap());
    let e = wait_for(&p, 60.0, |e| matches!(e, Event::Started { .. }));
    assert!(matches!(e, Event::Started { id, .. } if id == other), "{e:?}");

    // ...unless told to stop after this track.
    let third = p.load(Input::file(&a).unwrap(), true);
    p.queue(Input::file(&b).unwrap());
    wait_for(&p, 15.0, |e| matches!(e, Event::Started { id, .. } if *id == third));
    std::thread::sleep(Duration::from_millis(300));
    p.unqueue();
    // (The silent output can run several times slower than real time.)
    let e = wait_for(&p, 60.0, |e| matches!(e, Event::Started { .. } | Event::Finished { .. }));
    assert!(matches!(e, Event::Finished { id } if id == third), "{e:?}");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(p.status().state, State::Stopped);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn crossfade_starts_the_next_track_early() {
    let dir = std::env::temp_dir().join(format!("gamp-audio-xfade-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    tone(&a, 4.0, 44100, 440.0);
    tone(&b, 4.0, 44100, 660.0);
    // The last place heard in `a` before `b` takes over.
    let switch_at = |secs: f32| {
        let p = Player::new(OutputKind::Null).unwrap();
        p.set_crossfade(secs);
        let first = p.load(Input::file(&a).unwrap(), true);
        p.queue(Input::file(&b).unwrap());
        let (mut last, deadline) = (0.0, Instant::now() + Duration::from_secs(60));
        loop {
            let s = p.status();
            match s.track {
                Some(id) if id == first => last = s.position,
                Some(_) => return last,
                None => {}
            }
            assert!(Instant::now() < deadline, "the next track never started");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let gapless = switch_at(0.0);
    assert!(gapless > 3.8, "{gapless}");
    let faded = switch_at(1.0);
    assert!((2.8..3.3).contains(&faded), "{faded}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn speed_plays_faster_and_keeps_the_place() {
    let dir = std::env::temp_dir().join(format!("gamp-audio-speed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.wav");
    tone(&a, 3.0, 44100, 440.0);
    let play = |speed: f32| {
        let p = Player::new(OutputKind::Null).unwrap();
        p.set_next_speed(speed);
        p.load(Input::file(&a).unwrap(), true);
        wait_for(&p, 15.0, |e| matches!(e, Event::Started { .. }));
        let t = Instant::now();
        wait_for(&p, 60.0, |e| matches!(e, Event::Finished { .. }));
        t.elapsed().as_secs_f32()
    };
    let (normal, fast) = (play(1.0), play(2.0));
    let ratio = fast / normal;
    assert!((0.4..0.65).contains(&ratio), "{normal} s at 1x, {fast} s at 2x");
    // Changing speed while playing keeps the place.
    let p = Player::new(OutputKind::Null).unwrap();
    p.load(Input::file(&a).unwrap(), true);
    wait_for(&p, 15.0, |e| matches!(e, Event::Started { .. }));
    std::thread::sleep(Duration::from_millis(800));
    let before = p.status().position;
    p.set_speed(1.5);
    std::thread::sleep(Duration::from_millis(100));
    let after = p.status().position;
    assert!(after >= before - 0.05 && after < before + 0.6, "{before} -> {after}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Paused in the last seconds, with the whole track already decoded: Play goes on.
#[test]
fn play_goes_on_after_a_pause_near_the_end() {
    let dir = std::env::temp_dir().join(format!("gamp-audio-endpause-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let a = dir.join("a.wav");
    tone(&a, 2.0, 48000, 440.0);
    let p = Player::new(OutputKind::Null).unwrap();
    p.load(Input::file(&a).unwrap(), true);
    wait_for(&p, 15.0, |e| matches!(e, Event::Started { .. }));
    std::thread::sleep(Duration::from_millis(300));
    p.pause();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(p.status().state, State::Paused);
    p.play();
    wait_for(&p, 20.0, |e| matches!(e, Event::Finished { .. }));
    std::fs::remove_dir_all(&dir).ok();
}

/// A track shorter than the crossfade into it: the one after still plays.
#[test]
fn a_crossfade_into_a_short_track_moves_on() {
    let dir = std::env::temp_dir().join(format!("gamp-audio-short-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b, c) = (dir.join("a.wav"), dir.join("b.wav"), dir.join("c.wav"));
    tone(&a, 4.0, 48000, 440.0);
    tone(&b, 0.5, 48000, 660.0);
    tone(&c, 1.0, 48000, 880.0);
    let p = Player::new(OutputKind::Null).unwrap();
    p.set_crossfade(1.0);
    p.load(Input::file(&a).unwrap(), true);
    let b = p.queue(Input::file(&b).unwrap());
    wait_for(&p, 30.0, |e| matches!(e, Event::Started { id, .. } if *id == b));
    let c = p.queue(Input::file(&c).unwrap());
    wait_for(&p, 30.0, |e| matches!(e, Event::Started { id, .. } if *id == c));
    wait_for(&p, 30.0, |e| matches!(e, Event::Finished { id } if *id == c));
    std::fs::remove_dir_all(&dir).ok();
}

/// One sample that isn't a number must not silence the tracks after it.
#[test]
fn a_bad_sample_does_not_silence_what_follows() {
    let dir = std::env::temp_dir().join(format!("gamp-audio-nan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    let frames = 24000u32;
    let mut w = Vec::new();
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + frames * 4).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&3u16.to_le_bytes()); // float
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&48000u32.to_le_bytes());
    w.extend_from_slice(&(48000u32 * 4).to_le_bytes());
    w.extend_from_slice(&4u16.to_le_bytes());
    w.extend_from_slice(&32u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(frames * 4).to_le_bytes());
    for i in 0..frames {
        w.extend_from_slice(&if i == 5000 { f32::NAN } else { 0.1 }.to_le_bytes());
    }
    std::fs::write(&a, w).unwrap();
    tone(&b, 2.0, 48000, 440.0);
    let p = Player::new(OutputKind::Null).unwrap();
    p.load(Input::file(&a).unwrap(), true);
    let next = p.queue(Input::file(&b).unwrap());
    wait_for(&p, 20.0, |e| matches!(e, Event::Started { id, .. } if *id == next));
    // The tone is heard (a busy machine runs the silent output slowly).
    let until = Instant::now() + Duration::from_secs(10);
    let mut wave = vec![0f32; 512];
    while Instant::now() < until && !(wave.iter().all(|v| v.is_finite()) && wave.iter().any(|v| *v < -0.1)) {
        std::thread::sleep(Duration::from_millis(20));
        p.waveform(&mut wave);
    }
    assert!(wave.iter().all(|v| v.is_finite()) && wave.iter().any(|v| *v < -0.1), "{:?}", &wave[..8]);
    std::fs::remove_dir_all(&dir).ok();
}

/// A connection too slow for the music makes a few pauses, not a
/// tremble of tiny gaps.
#[test]
fn a_slow_connection_pauses_now_and_then_instead_of_trembling() {
    struct Slow(std::io::Cursor<Vec<u8>>, Instant, f64);
    impl std::io::Read for Slow {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            // Three times the pace of 48 kHz stereo in 16 bits; the output below is far faster.
            let due = Duration::from_secs_f64(self.0.position() as f64 / (48000.0 * 4.0 * self.2));
            std::thread::sleep(due.saturating_sub(self.1.elapsed()));
            let n = buf.len().min(2048);
            self.0.read(&mut buf[..n])
        }
    }
    let secs = 10u32;
    let bytes = secs * 48000 * 4;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    wav.extend_from_slice(&48000u32.to_le_bytes());
    wav.extend_from_slice(&(48000u32 * 4).to_le_bytes());
    wav.extend_from_slice(b"\x04\0\x10\0data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    wav.resize(44 + bytes as usize, 9);
    let p = Player::new(OutputKind::NullFast).unwrap();
    p.load(Input::stream(Slow(std::io::Cursor::new(wav), Instant::now(), 3.0), Some("wav".into())), true);
    let start = Instant::now();
    let mut done = false;
    while !done && start.elapsed() < Duration::from_secs(25) {
        done = p.events().try_iter().any(|e| matches!(e, Event::Finished { .. }));
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("{} gaps in {:.1} s", p.dropouts(), start.elapsed().as_secs_f64());
    assert!(done, "it never reached the end");
    assert!((1..=5).contains(&p.dropouts()), "{} gaps", p.dropouts());
}
