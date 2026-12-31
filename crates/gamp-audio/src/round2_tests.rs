//! Faults found in the second round of reading (December 30, 2026), each by the test that showed it.
use super::*;

const RATE: f32 = 48000.0;

fn wav(freq: f32, secs: f32, loud: f32) -> Vec<u8> {
    let n = (secs * RATE) as u32;
    let mut b = b"RIFF".to_vec();
    b.extend((36 + n * 4).to_le_bytes());
    b.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    b.extend(48000u32.to_le_bytes());
    b.extend((48000u32 * 4).to_le_bytes());
    b.extend(b"\x04\0\x10\0data");
    b.extend((n * 4).to_le_bytes());
    for i in 0..n {
        let v = ((std::f32::consts::TAU * freq * i as f32 / RATE).sin() * loud * 32767.0) as i16;
        b.extend(v.to_le_bytes());
        b.extend(v.to_le_bytes());
    }
    b
}

fn file(freq: f32, secs: f32) -> Input {
    loud(freq, secs, 0.3)
}

fn loud(freq: f32, secs: f32, l: f32) -> Input {
    Input::Media { source: Box::new(std::io::Cursor::new(wav(freq, secs, l))), ext: Some("wav".into()), duration: None, fragmented: false, start: 0.0, reopen: None }
}

/// Takes `wait` to open (a slow network).
fn slow(freq: f32, secs: f32, wait: u64) -> Input {
    Input::Later(Box::new(move || {
        std::thread::sleep(Duration::from_secs(wait));
        Ok(file(freq, secs))
    }))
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

fn heard(p: &Player) -> Vec<f32> {
    p.shared.heard.lock().unwrap().clone()
}

/// Seconds of `freq` in what was heard.
fn seconds_of(p: &Player, freq: f32) -> f32 {
    heard(p).chunks_exact(4800).filter(|w| level(w, freq) > 0.1).count() as f32 / 10.0
}

/// "Stop after this track" with a crossfade set: the song plays to its end.
#[test]
fn stop_after_with_a_crossfade_plays_the_song_to_its_end() {
    let p = Player::new(OutputKind::Null).unwrap();
    p.set_crossfade(5.0);
    let a = p.load(file(300.0, 20.0), true);
    p.queue(file(700.0, 60.0));
    until(&p, "12 s in", 200, |s| s.track == Some(a) && s.position > 12.0);
    p.unqueue();
    until(&p, "the end", 200, |s| s.state == State::Stopped);
    let got = seconds_of(&p, 300.0);
    assert!(got > 19.5, "{got:.1} s of a song of 20 s were heard");
}

/// The next row is a CUE track or a chapter (it begins inside its file): seeking back
/// in the last seconds of the song before must not make it begin at the file's start.
#[test]
fn a_part_lined_up_keeps_its_start_after_a_seek() {
    let p = Player::new(OutputKind::Null).unwrap();
    let a = p.load(file(300.0, 8.0), true);
    let b = p.queue_at(file(700.0, 60.0), 30.0);
    until(&p, "5 s in", 100, |s| s.track == Some(a) && s.position > 5.0);
    p.seek(3.0);
    until(&p, "the part", 100, |s| s.track == Some(b));
    let at = p.status().position;
    // (Seen some seconds late on a busy computer; the fault began it at 0.)
    assert!((29.9..50.0).contains(&at), "the part that begins at 30 s was begun at {at:.1} s");
}

/// A long crossfade into a short track (a skit, a jingle): the song before isn't cut off.
#[test]
fn a_crossfade_into_a_short_track_does_not_cut_the_song() {
    let p = Player::new(OutputKind::Null).unwrap();
    p.set_crossfade(6.0);
    let a = p.load(file(300.0, 20.0), true);
    let b = p.queue(loud(700.0, 1.0, 0.0));
    until(&p, "the short one", 200, |s| s.track == Some(b));
    p.queue(loud(700.0, 30.0, 0.0));
    until(&p, "after it", 200, |s| s.track > Some(b) && s.position > 1.0);
    let x = heard(&p);
    let got = seconds_of(&p, 300.0);
    // The steepest this tone gets from one sample to the next is 0.012.
    let step = x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    let _ = a;
    // How loud it was in its last 20 ms.
    let last = x.iter().rposition(|v| v.abs() > 0.001).unwrap();
    let end = level(&x[last - 960..last], 300.0) / 0.3;
    assert!(end < 0.3, "the song stops dead at {:.0}% of its loudness, {got:.1} s in of 20 (biggest step {step:.3})", end * 100.0);
}

/// The next song takes its time to open: the one that plays goes on to its end meanwhile.
#[test]
fn a_slow_next_song_does_not_hold_back_the_end_of_this_one() {
    let p = Player::new(OutputKind::Null).unwrap();
    p.set_crossfade(6.0);
    let a = p.load(file(300.0, 24.0), true);
    until(&p, "a", 50, |s| s.track == Some(a) && s.position > 0.3);
    p.seek(14.0);
    until(&p, "there", 50, |s| s.position > 14.2);
    p.shared.heard.lock().unwrap().clear();
    let b = p.queue(slow(700.0, 60.0, 60));
    until(&p, "b", 300, |s| s.track == Some(b) && s.position > 0.5);
    let x = heard(&p);
    // Silent where the first song should have been.
    let quiet = x.chunks_exact(480).position(|w| w.iter().all(|v| *v == 0.0)).map(|n| n as f32 / 100.0 + 14.2);
    assert!(quiet.is_none_or(|q| q > 23.5), "silence from {:.1} s on, in a song of 24 s", quiet.unwrap());
}

/// The next song hangs while it opens: this one can still be moved in.
#[test]
fn seeking_answers_while_the_next_song_opens() {
    let p = Player::new(OutputKind::Null).unwrap();
    let a = p.load(file(300.0, 9.0), true);
    // It opens when told to, which is never.
    let (_tell, told) = crossbeam_channel::bounded::<()>(1);
    p.queue(Input::Later(Box::new(move || { let _ = told.recv(); anyhow::bail!("gone") })));
    until(&p, "6 s in", 100, |s| s.track == Some(a) && s.position > 6.0);
    p.seek(1.0);
    let since = Instant::now();
    while p.status().position > 5.0 && since.elapsed().as_secs() < 30 {
        std::thread::sleep(Duration::from_millis(20));
    }
    let s = p.status();
    assert!(s.position < 5.0, "asked for 1 s; after {:?} it is at {:.1} s", since.elapsed(), s.position);
}
