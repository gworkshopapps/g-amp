//! Changing tracks by hand with a fade, by what comes out: every sample the
//! output takes is looked at. The tracks are tones of the same loudness, so a
//! gap shows as silence and a click as a step no tone makes.

use super::*;

const RATE: f32 = 48000.0;
const LOUD: f32 = 0.3;

/// `secs` of a tone, decoded elsewhere; each second comes after `wait`.
fn tone(freq: f32, secs: f32, opens: Duration, wait: Duration) -> Input {
    Input::Later(Box::new(move || {
        std::thread::sleep(opens);
        let (tx, chunks) = crossbeam_channel::bounded(2);
        std::thread::spawn(move || {
            let total = (secs * RATE) as usize;
            for from in (0..total).step_by(4800) {
                if from % 48000 == 0 && from > 0 {
                    std::thread::sleep(wait);
                }
                let v = (from..(from + 4800).min(total)).map(|i| (std::f32::consts::TAU * freq * i as f32 / RATE).sin() * LOUD);
                if tx.send(v.flat_map(|s| [s, s]).collect()).is_err() {
                    return;
                }
            }
        });
        Ok(Input::Pcm { rate: RATE as u32, channels: 2, duration: Some(secs as f64), chunks, seek: None })
    }))
}

fn quick(freq: f32) -> Input {
    tone(freq, 60.0, Duration::ZERO, Duration::ZERO)
}

/// Plays a first tone for a while.
fn playing() -> Player {
    let p = Player::new(OutputKind::Null).unwrap();
    p.load(quick(300.0), true);
    until(&p, "the first tone", |s| s.position > 0.3);
    p.shared.heard.lock().unwrap().clear();
    p
}

fn until(p: &Player, what: &str, done: impl Fn(&Status) -> bool) {
    // (On a busy machine the silent output runs many times slower than real time.)
    let end = Instant::now() + Duration::from_secs(300);
    while !done(&p.status()) {
        assert!(Instant::now() < end, "{what}: {:?}", p.status());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// How much of `freq` is in `x` (0 to about `LOUD`).
fn level(x: &[f32], freq: f32) -> f32 {
    let (mut c, mut s) = (0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        let a = std::f32::consts::TAU * freq * i as f32 / RATE;
        (c, s) = (c + v * a.cos(), s + v * a.sin());
    }
    2.0 * (c * c + s * s).sqrt() / x.len() as f32
}

/// No silence and no step anywhere in what came out.
fn smooth(p: &Player) -> Vec<f32> {
    let x = p.shared.heard.lock().unwrap().clone();
    // The steepest two tones (up to 900 Hz) get, mixed.
    let most = 2.0 * LOUD * std::f32::consts::TAU * 900.0 / RATE;
    for (i, w) in x.windows(2).enumerate() {
        assert!((w[1] - w[0]).abs() < most, "a click {:.3} s in: {} -> {}", i as f32 / RATE, w[0], w[1]);
    }
    for (i, w) in x.chunks_exact(480).enumerate() {
        let peak = w.iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!(peak > LOUD * 0.3, "silence {:.2} s in", i as f32 / 100.0);
    }
    assert_eq!(p.dropouts(), 0);
    x
}

#[test]
fn next_fades_over_without_a_gap() {
    let p = playing();
    let id = p.fade_to(quick(500.0), 0.0, 1.0);
    until(&p, "the next one", |s| s.track == Some(id) && s.position > 1.6);
    let x = smooth(&p);
    let end = &x[x.len() - 9600..];
    assert!(level(end, 500.0) > LOUD * 0.9 && level(end, 300.0) < LOUD * 0.05);
    // Both at once in the middle of it.
    assert!(x.chunks_exact(4800).any(|w| level(w, 300.0) > LOUD * 0.5 && level(w, 500.0) > LOUD * 0.5));
}

#[test]
fn a_slow_one_is_waited_for_with_music() {
    let p = playing();
    // Longer than the ring holds: the track before is still being decoded.
    let id = p.fade_to(tone(500.0, 60.0, Duration::from_secs(7), Duration::ZERO), 0.0, 1.0);
    let s = p.status();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((p.status().track, p.status().state), (None, State::Playing), "{s:?}: like any track that opens");
    until(&p, "the slow one", |s| s.track == Some(id) && s.position > 1.5);
    smooth(&p);
}

#[test]
fn next_many_times_quickly() {
    let p = playing();
    let mut id = 0;
    for (i, freq) in [400.0, 500.0, 600.0, 700.0, 800.0, 900.0].into_iter().enumerate() {
        // Some while the one before still opens, some in the middle of its fade.
        id = p.fade_to(tone(freq, 60.0, Duration::from_millis(40), Duration::ZERO), 0.0, 1.0);
        std::thread::sleep(Duration::from_millis(if i % 2 == 0 { 20 } else { 450 }));
    }
    until(&p, "the last one", |s| s.track == Some(id) && s.position > 1.6);
    let x = smooth(&p);
    assert!(level(&x[x.len() - 9600..], 900.0) > LOUD * 0.9);
}

#[test]
fn longer_than_the_ring_and_longer_than_the_track() {
    // Eight seconds: more of the track before is decoded for it.
    let p = playing();
    let id = p.fade_to(quick(500.0), 0.0, 8.0);
    until(&p, "seven seconds in", |s| s.track == Some(id) && s.position > 7.0);
    let x = smooth(&p);
    let end = &x[x.len() - 9600..];
    assert!((0.05..0.35).contains(&(level(end, 300.0) / LOUD)), "still fading: {}", level(end, 300.0) / LOUD);
    // A track shorter than the fade: the one queued behind it follows.
    let p = playing();
    let short = p.fade_to(tone(500.0, 1.0, Duration::ZERO, Duration::ZERO), 0.0, 4.0);
    let after = p.queue(quick(700.0));
    until(&p, "the short one", |s| s.track == Some(short));
    until(&p, "the one after", |s| s.track == Some(after) && s.position > 0.5);
    smooth(&p);
}

#[test]
fn near_the_end_with_the_next_already_decoded() {
    let p = Player::new(OutputKind::Null).unwrap();
    let first = p.load(tone(300.0, 3.0, Duration::ZERO, Duration::ZERO), true);
    p.queue(quick(700.0));
    until(&p, "near its end", |s| s.track == Some(first) && s.position > 1.5);
    p.shared.heard.lock().unwrap().clear();
    let id = p.fade_to(quick(500.0), 0.0, 1.0);
    until(&p, "the next one", |s| s.track == Some(id) && s.position > 1.5);
    let x = smooth(&p);
    assert!(x.chunks_exact(4800).all(|w| level(w, 700.0) < LOUD * 0.2), "the one that was queued isn't heard");
}

#[test]
fn pause_and_stop_in_the_middle() {
    let p = playing();
    let id = p.fade_to(quick(500.0), 0.0, 2.0);
    until(&p, "in the fade", |s| s.track == Some(id) && s.position > 0.7);
    p.pause();
    std::thread::sleep(Duration::from_millis(200));
    let (at, n) = (p.status().position, p.shared.heard.lock().unwrap().len());
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((p.status().position, p.shared.heard.lock().unwrap().len()), (at, n), "paused");
    p.play();
    until(&p, "it goes on", |s| s.position > 2.5);
    smooth(&p);
    // Paused while it opens: it waits there, and Play starts it.
    let id = p.fade_to(tone(700.0, 60.0, Duration::from_millis(300), Duration::ZERO), 0.0, 1.0);
    p.pause();
    until(&p, "open and paused", |s| s.track == Some(id));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!((p.status().state, p.status().position), (State::Paused, 0.0));
    p.play();
    until(&p, "played", |s| s.position > 0.5);
    // Stopped while the next one opens: silence, and it stays so.
    p.fade_to(tone(800.0, 60.0, Duration::from_millis(300), Duration::ZERO), 0.0, 1.0);
    p.stop();
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!((p.status().state, p.status().track), (State::Stopped, None));
}

#[test]
fn one_that_cannot_be_opened_and_the_one_after() {
    let p = playing();
    let bad = p.fade_to(Input::Later(Box::new(|| anyhow::bail!("gone"))), 0.0, 1.0);
    let e = std::iter::from_fn(|| p.events().recv_timeout(Duration::from_secs(20)).ok()).find(|e| matches!(e, Event::Error { .. })).unwrap();
    assert!(matches!(e, Event::Error { id, .. } if id == bad));
    let id = p.fade_to(quick(500.0), 0.0, 1.0);
    until(&p, "the one after", |s| s.track == Some(id) && s.position > 1.5);
    smooth(&p);
    // With nothing after it, the music ends.
    p.fade_to(Input::Later(Box::new(|| anyhow::bail!("gone"))), 0.0, 1.0);
    until(&p, "stopped", |s| s.state == State::Stopped);
}

/// What comes for the new track while it opens is for it, not the old one.
#[test]
fn a_track_that_pauses_on_the_way_and_what_is_queued_behind() {
    let p = playing();
    let id = p.fade_to(tone(500.0, 4.0, Duration::from_millis(300), Duration::from_millis(400)), 0.0, 1.0);
    let after = p.queue(quick(700.0));
    until(&p, "the next one", |s| s.track == Some(id));
    until(&p, "the one behind", |s| s.track == Some(after) && s.position > 0.3);
    smooth(&p);
}
