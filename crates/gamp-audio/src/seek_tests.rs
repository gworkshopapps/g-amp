//! From the fourth round of reading (December 31, 2026): the engine.
use super::*;

fn wav(secs: u32) -> Vec<u8> {
    let n = secs * 48000;
    let mut b = b"RIFF".to_vec();
    b.extend((36 + n * 4).to_le_bytes());
    b.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    b.extend(48000u32.to_le_bytes());
    b.extend((48000u32 * 4).to_le_bytes());
    b.extend(b"\x04\0\x10\0data");
    b.extend((n * 4).to_le_bytes());
    for i in 0..n {
        let v = ((std::f32::consts::TAU * 300.0 * i as f32 / 48000.0).sin() * 9000.0) as i16;
        b.extend(v.to_le_bytes());
        b.extend(v.to_le_bytes());
    }
    b
}

fn file(secs: u32) -> Input {
    Input::Media { source: Box::new(std::io::Cursor::new(wav(secs))), ext: Some("wav".into()), duration: None, fragmented: false, start: 0.0, reopen: None }
}

fn until(p: &Player, what: &str, done: impl Fn(&Status) -> bool) {
    let end = Instant::now() + Duration::from_secs(240);
    while !done(&p.status()) {
        assert!(Instant::now() < end, "{what}: {:?}", p.status());
        std::thread::sleep(Duration::from_millis(3));
    }
}



/// The arrow key held down in a song whose server takes a fifth of a second for each jump.
#[test]
fn held_arrow_key_on_a_network_song() {
    use std::sync::atomic::AtomicUsize;
    let (tx, chunks) = crossbeam_channel::bounded::<Vec<f32>>(4);
    std::thread::spawn(move || while tx.send(vec![0.1; 9600]).is_ok() {});
    let jumps = Arc::new(AtomicUsize::new(0));
    let n = jumps.clone();
    let seek: Box<dyn FnMut(f64) + Send> = Box::new(move |_| {
        n.fetch_add(1, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(200));
    });
    let p = Player::new(OutputKind::Null).unwrap();
    p.load(Input::Pcm { rate: 48000, channels: 2, duration: Some(3600.0), chunks, seek: Some(seek) }, true);
    until(&p, "plays", |s| s.state == State::Playing && s.position > 0.5);
    for i in 1..=40 {
        p.seek(5.0 * i as f64);
    }
    until(&p, "there", |s| s.position >= 200.0);
    let n = jumps.load(Ordering::Relaxed);
    assert!(n <= 5, "{n} jumps, one after the other, before the last one: {:.0} s without music", n as f64 * 0.2);
}
