//! From the second round of reading (December 30, 2026): lengths, in files as people have them.
use gamp_audio::Input;
use gamp_audio::decode::Source;
use std::path::PathBuf;

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-round2-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sh(cmd: &str) {
    let o = std::process::Command::new("sh").arg("-c").arg(cmd).output().unwrap();
    assert!(o.status.success(), "{cmd}: {}", String::from_utf8_lossy(&o.stderr));
}

fn frames(s: &mut Source) -> (f64, Option<String>) {
    let (mut n, mut buf) = (0usize, Vec::new());
    loop {
        match s.next(&mut buf) {
            Ok(Some(())) => n += buf.len() / 2,
            Ok(None) => return (n as f64 / s.info().rate as f64, None),
            Err(e) => return (n as f64 / s.info().rate as f64, Some(e.to_string())),
        }
    }
}

fn check(cases: &[(&str, &str, f64)]) {
    let d = dir();
    let mut bad = Vec::new();
    for (name, make, secs) in cases {
        let p = d.join(name);
        sh(&format!("cd '{}' && {}", d.display(), make.replace("OUT", name)));
        let mut s = match Source::open(Input::file(&p).unwrap()) {
            Ok(s) => s,
            Err(e) => { bad.push(format!("{name}: {e}")); continue }
        };
        let i = s.info().clone();
        let (got, err) = frames(&mut s);
        println!("{name}: says {:?}, seekable {}, plays {got:.3} of {secs}, {} Hz, {err:?}", i.duration, i.seekable, i.rate);
        if i.duration.is_none_or(|x| (x - secs).abs() > 0.15) { bad.push(format!("{name}: length shown {:?}, it is {secs} s", i.duration)); }
        if (got - secs).abs() > 0.1 || err.is_some() { bad.push(format!("{name}: {got:.2} s of {secs} play {err:?}")); }
        if !i.seekable { bad.push(format!("{name}: can't be moved in")); continue }
        for at in [0.0, secs / 2.0, secs - 0.05] {
            let Ok(mut s) = Source::open(Input::file(&p).unwrap()) else { continue };
            if let Err(e) = s.seek(at) { bad.push(format!("{name}: seek to {at}: {e}")); continue }
            let (left, _) = frames(&mut s);
            // (Up to two frames are lost after a seek; an MP3 of 8 kHz has long ones.)
            if (left - (secs - at)).abs() > 0.15 { bad.push(format!("{name}: {left:.2} s left after a seek to {at:.2} of {secs}")); }
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

const T: &str = "ffmpeg -v error -y -f lavfi -i sine=frequency=440:sample_rate=";

/// Files a program wrote without going back to fill in the length (recorders, a pipe).
#[test]
fn recordings_with_no_length_in_the_header() {
    let c = |rate: &str, more: &str| format!("{T}{rate}:duration=20 {more}");
    let cases = [
        ("pipe.wav", c("44100", "-f wav - | cat > OUT"), 20.0),
        ("pipe.flac", c("44100", "-f flac - | cat > OUT"), 20.0),
        ("pipe.aiff", c("44100", "-f aiff - | cat > OUT"), 20.0),
        ("pipe.mka", c("44100", "-c:a flac -f matroska - | cat > OUT"), 20.0),
        ("pipe.aac", c("44100", "-f adts - | cat > OUT"), 20.0),
        ("pipe.opus", c("48000", "-c:a libopus -f opus - | cat > OUT"), 20.0),
        ("pipe.caf", c("44100", "-c:a pcm_s16le -f caf OUT"), 20.0),
    ];
    let cases: Vec<(&str, &str, f64)> = cases.iter().map(|(a, b, c)| (*a, b.as_str(), *c)).collect();
    check(&cases);
}

#[test]
fn ordinary_and_odd_songs_have_the_right_length() {
    let c = |rate: &str, secs: &str, more: &str| format!("{T}{rate}:duration={secs} {more} OUT");
    let cases = [
        ("m8k.wav", c("8000", "3", "-ac 1"), 3.0), ("s24.wav", c("96000", "3", "-ac 2 -c:a pcm_s24le"), 3.0), ("f32.wav", c("192000", "3", "-ac 2 -c:a pcm_f32le"), 3.0),
        ("u8.wav", c("11025", "3", "-c:a pcm_u8"), 3.0), ("s32.aiff", c("48000", "3", "-c:a pcm_s32be"), 3.0), ("s24.flac", c("96000", "3", "-ac 2 -sample_fmt s32"), 3.0),
        ("alac24.m4a", c("96000", "3", "-ac 2 -c:a alac -sample_fmt s32p"), 3.0), ("mono.mp3", c("22050", "3", "-ac 1"), 3.0), ("low.mp3", c("8000", "3", "-ac 1 -b:a 16k"), 3.0),
        ("mono.m4a", c("44100", "3", "-ac 1 -c:a aac"), 3.0), ("low.m4a", c("22050", "3", "-ac 2 -c:a aac"), 3.0), ("mono.opus", c("48000", "3", "-ac 1 -c:a libopus"), 3.0),
        ("s.wv", c("44100", "3", "-ac 2 -c:a wavpack"), 3.0), ("vbr.mp3", c("44100", "33", "-q:a 2"), 33.0), ("a.ogg", c("44100", "3", "-ac 2 -c:a vorbis -strict -2"), 3.0),
        ("tiny.mp3", c("44100", "0.2", ""), 0.2), ("tiny.wav", c("44100", "0.2", ""), 0.2), ("tiny.flac", c("44100", "0.2", ""), 0.2), ("tiny.m4a", c("44100", "0.2", "-c:a aac"), 0.2),
        ("mulaw.wav", c("8000", "3", "-c:a pcm_mulaw"), 3.0), ("adpcm.wav", c("44100", "3", "-c:a adpcm_ms"), 3.0), ("frag.m4a", c("44100", "20", "-c:a aac -movflags frag_keyframe+empty_moov -frag_duration 1000000"), 20.0),
    ];
    let cases: Vec<(&str, &str, f64)> = cases.iter().map(|(a, b, c)| (*a, b.as_str(), *c)).collect();
    check(&cases);
}

/// A recorder that lost its power never wrote the sizes: they are still 0, and the sound is there.
#[test]
fn a_wav_whose_sizes_were_never_written() {
    let make = format!("{T}44100:duration=20 -bitexact OUT && printf '\\0\\0\\0\\0' | dd of=OUT bs=1 seek=4 conv=notrunc 2>/dev/null && printf '\\0\\0\\0\\0' | dd of=OUT bs=1 seek=40 conv=notrunc 2>/dev/null");
    check(&[("lost.wav", make.as_str(), 20.0)]);
}
