//! Damaged and odd files (made with ffmpeg), as found by reading on December 30, 2026.
use gamp_audio::decode::Source;
use gamp_audio::Input;
use std::path::PathBuf;

fn made(name: &str, codec: &[&str], secs: u32) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-odd-files-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join(name);
    let src = format!("sine=frequency=440:sample_rate=44100:duration={secs}");
    let o = std::process::Command::new("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", &src, "-ac", "2"]).args(codec).arg(&p).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    p
}

/// Seconds that come out, and how it ended.
fn left(s: &mut Source) -> (f64, Option<String>) {
    let (mut secs, mut b) = (0.0, Vec::new());
    loop {
        match s.next(&mut b) {
            Ok(Some(())) => secs += b.len() as f64 / 2.0 / s.info().rate as f64,
            Ok(None) => return (secs, None),
            Err(e) => return (secs, Some(e.to_string())),
        }
    }
}

/// 64 bad bytes in the middle (a disk error, a bad download): a moment is lost, not the rest.
#[test]
fn one_damaged_spot_does_not_end_the_song() {
    let mut bad = Vec::new();
    for (name, codec) in [("a.mp3", vec!["-b:a", "128k"]), ("a.flac", vec![]), ("aac.m4a", vec!["-c:a", "aac"]), ("alac.m4a", vec!["-c:a", "alac"])] {
        let p = made(name, &codec, 20);
        let mut f = std::fs::read(&p).unwrap();
        let n = f.len();
        f[n / 2..n / 2 + 64].fill(0x55);
        std::fs::write(&p, f).unwrap();
        let (secs, how) = left(&mut Source::open(Input::file(&p).unwrap()).unwrap());
        println!("{name}: {secs:.1} s of 20, {how:?}");
        if secs < 19.0 { bad.push(format!("{name}: {secs:.1} s of 20, then: {}", how.unwrap_or_default())) }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// AAC radio: the connection breaks inside a frame and goes on inside another one (as after every reconnect).
#[test]
fn aac_radio_goes_on_after_a_reconnect() {
    let f = std::fs::read(made("radio.aac", &["-c:a", "aac", "-b:a", "128k"], 20)).unwrap();
    let (mut stops, mut worst, mut why) = (0, 20.0f64, String::new());
    for i in 0..100usize {
        let cut = f.len() / 4 + i * 137;
        let mut all = f[..cut].to_vec();
        all.extend(&f[f.len() / 4 + i * 211..]);
        let (secs, how) = left(&mut Source::open(Input::stream(std::io::Cursor::new(all), Some("aac".into()))).unwrap());
        if let Some(e) = how { stops += 1; worst = worst.min(secs); why = e; }
    }
    println!("{stops} of 100 end the station, the earliest after {worst:.1} s of about 20: {why}");
    assert_eq!(stops, 0, "of 100 reconnects end the station ({why})");
}

/// Moving the slider in an ADPCM WAV (voice recorders, old games).
#[test]
fn an_adpcm_wav_plays_on_after_a_seek() {
    let mut bad = Vec::new();
    for codec in ["adpcm_ms", "adpcm_ima_wav"] {
        let p = made(&format!("{codec}.wav"), &["-c:a", codec], 20);
        let mut s = Source::open(Input::file(&p).unwrap()).unwrap();
        s.seek(5.0).unwrap();
        let (secs, _) = left(&mut s);
        if (secs - 15.0).abs() > 0.5 { bad.push(format!("{codec}: {secs:.1} s left of 15")) }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// A download that stopped half way, or one bad page: still has a length and can be moved in.
#[test]
fn an_ogg_cut_short_can_still_be_moved_in() {
    let p = made("cut.ogg", &["-c:a", "vorbis", "-strict", "-2"], 60);
    let f = std::fs::read(&p).unwrap();
    assert!(Source::open(Input::file(&p).unwrap()).unwrap().info().seekable, "control: whole");
    std::fs::write(&p, &f[..f.len() * 7 / 10]).unwrap();
    let mut s = Source::open(Input::file(&p).unwrap()).unwrap();
    assert!(s.info().seekable, "42 of 60 s are there: length {:?}, seekable {}", s.info().duration, s.info().seekable);
    let whole = s.info().duration.unwrap();
    assert!((38.0..46.0).contains(&whole), "{whole}");
    // (What is there: the page that was cut through is gone.)
    let there = left(&mut Source::open(Input::file(&p).unwrap()).unwrap()).0;
    assert!((there - whole).abs() < 2.0, "{there} of {whole}");
    for to in [30.0, 5.0, whole - 3.0] {
        s.seek(to).unwrap();
        let (secs, how) = left(&mut s);
        assert!((secs - (there - to)).abs() < 0.2, "from {to}: {secs:.1} s of {:.1}, {how:?}", there - to);
    }
}

/// An m4a some tagger put an ID3v2 tag in front of.
#[test]
fn an_m4a_behind_an_id3_tag_plays() {
    let p = made("tagged.m4a", &["-c:a", "aac"], 5);
    let mut f = b"ID3\x03\0\0\0\0\0\x0a\0\0\0\0\0\0\0\0\0\0".to_vec();
    f.extend(std::fs::read(&p).unwrap());
    std::fs::write(&p, f).unwrap();
    let mut s = Source::open(Input::file(&p).unwrap()).unwrap();
    let (secs, how) = left(&mut s);
    assert!(secs > 4.5, "{secs:.1} s of 5: {how:?}");
}

/// A kind of sound the decoder can't do is still said, not passed over in silence.
#[test]
fn nothing_but_bad_frames_is_an_error() {
    let mut f = std::fs::read(made("noise.aac", &["-c:a", "aac"], 20)).unwrap();
    let mut at = 0;
    while at + 7 < f.len() {
        let len = (usize::from(f[at + 3] & 3) << 11) | usize::from(f[at + 4]) << 3 | usize::from(f[at + 5]) >> 5;
        let end = (at + len).min(f.len());
        f[at + 7..end].fill(0x55);
        at = end;
    }
    let (secs, how) = left(&mut Source::open(Input::stream(std::io::Cursor::new(f), Some("aac".into()))).unwrap());
    assert!(secs < 1.0 && how.is_some(), "{secs:.1} s, {how:?}");
}

/// 5.1 WavPack in floats, by ffmpeg 4.4: the decoder can't read it. Said, not passed over without a word.
#[test]
fn a_song_that_cannot_be_decoded_at_all_is_an_error() {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/old-5.1.wv");
    let (secs, how) = left(&mut Source::open(Input::file(&p).unwrap()).unwrap());
    assert!(secs > 0.04 || how.is_some(), "{secs} s, {how:?}");
}
