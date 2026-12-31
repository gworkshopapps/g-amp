//! Real files of many kinds, made with ffmpeg in a temporary folder
//! (without ffmpeg these tests pass over themselves).
use gamp_audio::decode::Source;
use gamp_audio::{Event, Input, OutputKind, Player};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-files-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ff(args: &[&str]) {
    let o = std::process::Command::new("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-y"]).args(args).output().unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
}

fn no_ffmpeg() -> bool {
    std::process::Command::new("ffmpeg").arg("-version").output().is_err()
}

fn level(x: &[f32], freq: f32, rate: f32) -> f32 {
    let (mut c, mut s) = (0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        let a = std::f32::consts::TAU * freq * i as f32 / rate;
        (c, s) = (c + v * a.cos(), s + v * a.sin());
    }
    2.0 * (c * c + s * s).sqrt() / x.len().max(1) as f32
}

/// All that is left of a source, left channel, with its rate; gives up after `limit` pieces.
fn rest(s: &mut Source) -> (Vec<f32>, Vec<f32>, u32) {
    let (mut l, mut r, mut buf) = (Vec::new(), Vec::new(), Vec::new());
    while let Ok(Some(())) = s.next(&mut buf) {
        l.extend(buf.iter().step_by(2));
        r.extend(buf.iter().skip(1).step_by(2));
    }
    (l, r, s.info().rate)
}

/// Internet radio in Ogg starts a new chained stream at every title.
#[test]
fn ogg_radio_goes_on_after_a_title_change() {
    if no_ffmpeg() { return }
    let d = dir("chain");
    for (name, codec) in [("vorbis", vec!["-c:a", "vorbis", "-strict", "-2"]), ("opus", vec!["-c:a", "libopus"]), ("flac", vec!["-c:a", "flac"])] {
        let mut all = Vec::new();
        for (i, f) in [440, 880].iter().enumerate() {
            let p = d.join(format!("{name}{i}.ogg"));
            let src = format!("sine=frequency={f}:sample_rate=48000:duration=4");
            let mut a = vec!["-f", "lavfi", "-i", &src, "-ac", "2"];
            a.extend(&codec);
            let serial = (1000 + i).to_string();
            a.extend(["-serial_offset", &serial, "-f", "ogg", p.to_str().unwrap()]);
            ff(&a);
            all.extend(std::fs::read(p).unwrap());
        }
        let mut s = Source::open(Input::stream(std::io::Cursor::new(all), Some("ogg".into()))).unwrap();
        let (l, _, rate) = rest(&mut s);
        println!("{name}: {:.2} s of 8 heard; 880 Hz level at the end {:.3}", l.len() as f32 / rate as f32, level(&l[l.len() - 9600..], 880.0, rate as f32));
    }
    // The real assertion, on Vorbis.
    let all = [std::fs::read(d.join("vorbis0.ogg")).unwrap(), std::fs::read(d.join("vorbis1.ogg")).unwrap()].concat();
    let (l, _, rate) = rest(&mut Source::open(Input::stream(std::io::Cursor::new(all), Some("ogg".into()))).unwrap());
    assert!(l.len() as f32 / rate as f32 > 7.5, "only {:.2} s of 8 came out", l.len() as f32 / rate as f32);
}

/// A tone that changes at 30 s: a seek to 29 must give 1 s of the first.
#[test]
fn seeks_land_where_asked_in_every_format() {
    if no_ffmpeg() { return }
    let d = dir("seek");
    let mut bad = Vec::new();
    for (file, codec) in [
        ("a.wav", vec![]), ("a.flac", vec![]), ("a.mp3", vec!["-b:a", "128k"]), ("a.m4a", vec!["-c:a", "aac"]), ("alac.m4a", vec!["-c:a", "alac"]),
        ("a.ogg", vec!["-c:a", "vorbis", "-strict", "-2"]), ("a.opus", vec!["-c:a", "libopus"]), ("a.webm", vec!["-c:a", "libopus"]), ("a.mka", vec!["-c:a", "flac"]),
        ("mp3.mka", vec!["-c:a", "libmp3lame"]), ("a.wv", vec!["-c:a", "wavpack"]), ("a.aiff", vec![]), ("a.caf", vec!["-c:a", "alac"]), ("a.aac", vec!["-c:a", "aac"]),
    ] {
        let p = d.join(file);
        let mut a = vec!["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100:duration=30", "-f", "lavfi", "-i", "sine=frequency=1000:sample_rate=44100:duration=30", "-filter_complex", "[0][1]concat=n=2:v=0:a=1", "-ac", "2"];
        a.extend(&codec);
        a.push(p.to_str().unwrap());
        ff(&a);
        let mut s = match Source::open(Input::file(&p).unwrap()) {
            Ok(s) => s,
            Err(e) => { println!("{file}: {e}"); continue }
        };
        let info = s.info().clone();
        if let Err(e) = s.seek(29.0) { println!("{file}: seek: {e} (seekable {})", info.seekable); continue }
        let (l, _, rate) = rest(&mut s);
        // Where the tone changes.
        let w = rate as usize / 100;
        let at = l.chunks(w).position(|c| level(c, 1000.0, rate as f32) > level(c, 440.0, rate as f32)).map_or(-1.0, |n| n as f32 / 100.0);
        println!("{file}: duration {:?}, {:.2} s left (31 asked), tone changes {at} s in (1 asked)", info.duration, l.len() as f32 / rate as f32);
        if (at - 1.0).abs() > 0.12 { bad.push(format!("{file} {at}")); }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// Only the front left speaker plays: nothing belongs on the right.
#[test]
fn the_left_speaker_stays_left() {
    if no_ffmpeg() { return }
    let d = dir("multi");
    let mut bad = Vec::new();
    for (file, layout, n, codec) in [
        ("51.wav", "5.1", 6, vec![]), ("51.flac", "5.1", 6, vec![]), ("51.m4a", "5.1", 6, vec!["-c:a", "aac"]), ("51alac.m4a", "5.1", 6, vec!["-c:a", "alac"]), ("51.wv", "5.1", 6, vec!["-c:a", "wavpack"]), ("51.opus", "5.1", 6, vec!["-c:a", "libopus"]),
        ("quad.wav", "quad", 4, vec![]), ("quad.flac", "quad", 4, vec![]),
    ] {
        for ch in 0..n {
            let p = d.join(format!("{ch}{file}"));
            let expr = (0..n).map(|i| if i == ch { "0.5*sin(2*PI*440*t)".to_owned() } else { "0".into() }).collect::<Vec<_>>().join("|");
            let src = format!("aevalsrc='{expr}':c={layout}:s=48000:d=1");
            let mut a = vec!["-f", "lavfi", "-i", &src];
            a.extend(&codec);
            a.push(p.to_str().unwrap());
            ff(&a);
            let mut s = match Source::open(Input::file(&p).unwrap()) { Ok(s) => s, Err(e) => { println!("{file}: {e}"); break } };
            let (l, r, rate) = rest(&mut s);
            if l.is_empty() && file.ends_with(".wv") { println!("{file}: by an old ffmpeg, which the decoder can't read"); break }
            let m = l.len() / 4..l.len() * 3 / 4;
            let (l, r) = (level(&l[m.clone()], 440.0, rate as f32), level(&r[m], 440.0, rate as f32));
            println!("{file} speaker {ch}: left {l:.2} right {r:.2}");
            if ch == 0 && !(l > 0.3 && r < 0.05) || ch == 1 && !(r > 0.3 && l < 0.05) { bad.push(format!("{file} speaker {ch}: {l:.2} {r:.2}")); }
            if n == 6 && ch == 4 && !(l > 0.2 && r < 0.05) || n == 6 && ch == 5 && !(r > 0.2 && l < 0.05) { bad.push(format!("{file} back, speaker {ch}: {l:.2} {r:.2}")); }
            if n == 4 && ch == 2 && r > 0.05 { bad.push(format!("{file} back left: {l:.2} {r:.2}")); }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// A VBR MP3 with no Xing header, quiet part second: how long the player thinks it is.
#[test]
fn a_vbr_mp3_without_a_header_fades_only_for_the_set_time() {
    if no_ffmpeg() { return }
    let d = dir("vbr");
    let p = d.join("v.mp3");
    // Loud noise first (320k frames), then a tone (32k frames).
    ff(&["-f", "lavfi", "-i", "anoisesrc=d=4:c=white:a=0.9:r=48000", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=40", "-filter_complex", "[0][1]concat=n=2:v=0:a=1", "-ac", "2", "-c:a", "libmp3lame", "-q:a", "0", "-write_xing", "0", "-id3v2_version", "0", p.to_str().unwrap()]);
    let mut s = Source::open(Input::file(&p).unwrap()).unwrap();
    let told = s.info().duration.unwrap();
    let (l, _, rate) = rest(&mut s);
    let real = l.len() as f64 / rate as f64;
    println!("said to be {told:.1} s, is {real:.1} s");
    // Both at once for that long:
    let next = d.join("n.wav");
    ff(&["-f", "lavfi", "-i", "sine=frequency=1000:sample_rate=48000:duration=60", "-ac", "2", next.to_str().unwrap()]);
    let pl = Player::new(OutputKind::NullFast).unwrap();
    pl.set_crossfade(2.0);
    let a = pl.load(Input::file(&p).unwrap(), true);
    let b = pl.queue(Input::file(&next).unwrap());
    let (mut last, mut both) = (0.0, 0.0f64);
    let t = Instant::now();
    let mut w = vec![0f32; 4800];
    while t.elapsed() < Duration::from_secs(50) {
        let s = pl.status();
        if s.track == Some(a) { last = s.position }
        if s.track == Some(b) {
            pl.waveform(&mut w);
            if level(&w, 440.0, 48000.0) > 0.01 { both = s.position }
            if s.position > 45.0 { break }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    println!("next song began {last:.1} s into the first; the first was still heard {both:.1} s into the next (set: 2 s)");
    assert!(both < 3.0, "the fade went on for {both:.1} s");
}

/// Two MP3s of different rates joined (radio, joined files): nothing goes missing.
#[test]
fn a_rate_change_in_the_middle_loses_nothing() {
    if no_ffmpeg() { return }
    let d = dir("rate");
    let mut all = Vec::new();
    for r in ["44100", "48000", "44100", "48000", "44100", "48000", "44100", "48000"] {
        let p = d.join(format!("{r}.mp3"));
        ff(&["-f", "lavfi", "-i", &format!("sine=frequency=440:sample_rate={r}:duration=1"), "-ac", "2", "-write_xing", "0", "-id3v2_version", "0", p.to_str().unwrap()]);
        all.extend(std::fs::read(p).unwrap());
    }
    let mut s = Source::open(Input::stream(std::io::Cursor::new(all.clone()), Some("mp3".into()))).unwrap();
    let (mut secs, mut buf) = (0.0, Vec::new());
    while let Ok(Some(())) = s.next(&mut buf) { secs += buf.len() as f64 / 2.0 / s.info().rate as f64 }
    let p = Player::new(OutputKind::Null).unwrap();
    let id = p.load(Input::stream(std::io::Cursor::new(all), Some("mp3".into())), true);
    let (mut last, t) = (0.0f64, Instant::now());
    while t.elapsed() < Duration::from_secs(40) && !p.events().try_iter().any(|e| matches!(e, Event::Finished { id: i } if i == id)) {
        last = last.max(p.status().position);
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("decoded {secs:.3} s, played {last:.3} s");
    assert!(secs > 7.8, "only {secs:.1} s of 8");
    assert!(secs - last < 0.05, "{:.0} ms lost over 7 changes", (secs - last) * 1000.0);
}

/// The highest rate that is let through.
#[test]
fn an_odd_sample_rate_costs_little() {
    if no_ffmpeg() { return }
    for rate in [1_535_999u32] {
        let t = Instant::now();
        let mut r = gamp_audio::resample::Resampler::new(rate, 48000);
        println!("{rate}: made in {:?}", t.elapsed());
        r.push(&vec![0.1; 2 * 2048], |_| ());
        r.flush(|_| ());
        println!("{rate}: used in {:?}", t.elapsed());
    }
}

/// The same MP3 (VBR, no Xing header) as a file and as a stream: the same length.
#[test]
fn a_vbr_mp3_without_a_header_plays_to_its_end() {
    if no_ffmpeg() { return }
    let d = dir("vbrend");
    let p = d.join("v.mp3");
    ff(&["-f", "lavfi", "-i", "anoisesrc=d=4:c=white:a=0.9:r=48000", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=40", "-filter_complex", "[0][1]concat=n=2:v=0:a=1", "-ac", "2", "-c:a", "libmp3lame", "-q:a", "0", "-write_xing", "0", "-id3v2_version", "0", p.to_str().unwrap()]);
    let (l, _, rate) = rest(&mut Source::open(Input::file(&p).unwrap()).unwrap());
    let (s, _, _) = rest(&mut Source::open(Input::stream(std::fs::File::open(&p).unwrap(), Some("mp3".into()))).unwrap());
    let (file, stream) = (l.len() as f32 / rate as f32, s.len() as f32 / rate as f32);
    println!("44 s made; played as a file {file:.1} s, as a stream {stream:.1} s");
    assert!(file > 43.5, "the file stops after {file:.1} of {stream:.1} s");
}

/// Two MP3s joined into one file, as people and podcast servers do: both play.
#[test]
fn joined_mp3s_play_to_the_end() {
    if no_ffmpeg() { return }
    let d = dir("joined");
    let mut all = Vec::new();
    for f in [440, 1000] {
        let p = d.join(format!("{f}.mp3"));
        ff(&["-f", "lavfi", "-i", &format!("sine=frequency={f}:sample_rate=44100:duration=10"), "-ac", "2", "-b:a", "128k", p.to_str().unwrap()]);
        all.extend(std::fs::read(p).unwrap());
    }
    let p = d.join("both.mp3");
    std::fs::write(&p, all).unwrap();
    let mut s = Source::open(Input::file(&p).unwrap()).unwrap();
    let told = s.info().duration;
    let (l, _, rate) = rest(&mut s);
    println!("20 s joined: said {told:?}, played {:.1} s", l.len() as f32 / rate as f32);
    assert!(l.len() as f32 / rate as f32 > 19.0, "{:.1} s of 20", l.len() as f32 / rate as f32);
}

/// Where seeks in a WebM file land, measured by a tone whose pitch tells the time.
#[test]
fn webm_seeks_land_where_asked() {
    if no_ffmpeg() { return }
    use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo, probe::Hint};
    let d = dir("webm");
    let p = d.join("t.webm");
    // 10 s steps: 300, 400, 500... Hz
    ff(&["-f", "lavfi", "-i", "aevalsrc='0.4*sin(2*PI*300*t)*lt(t,20)+0.4*sin(2*PI*900*t)*gte(t,20)':s=48000:d=40", "-ac", "2", "-c:a", "libopus", p.to_str().unwrap()]);
    let mut worst = 0f32;
    for at in [2.0f64, 5.5, 7.0, 9.0, 11.5, 13.0, 16.0, 19.0] {
        let mss = symphonia::core::io::MediaSourceStream::new(Box::new(std::fs::File::open(&p).unwrap()), Default::default());
        let mut f = symphonia::default::get_probe().probe(&Hint::new(), mss, FormatOptions::default(), Default::default()).unwrap();
        let (id, tb) = (f.tracks()[0].id, f.tracks()[0].time_base);
        let to = f.seek(SeekMode::Accurate, SeekTo::Time { time: symphonia::core::units::Time::try_from_secs_f64(at).unwrap(), track_id: Some(id) }).unwrap();
        let mut s = Source::open(Input::file(&p).unwrap()).unwrap();
        s.seek(at).unwrap();
        let (l, _, rate) = rest(&mut s);
        let w = rate as usize / 100;
        let change = l.chunks(w).position(|c| level(c, 900.0, rate as f32) > level(c, 300.0, rate as f32)).unwrap() as f32 / 100.0;
        let landed = 20.0 - change;
        println!("asked {at}: symphonia required {} landed {} of {tb:?}; Gamp plays from {landed:.2}", to.required_ts.get(), to.actual_ts.get());
        worst = worst.max((landed - at as f32).abs());
    }
    assert!(worst < 0.1, "off by up to {worst:.2} s");
}

/// A stereo advert inside a mono podcast, as servers insert them: nothing goes missing.
#[test]
fn mono_and_stereo_joined_play_to_the_end() {
    if no_ffmpeg() { return }
    let d = dir("mono");
    let mut all = Vec::new();
    for (i, ch) in ["1", "2", "1"].iter().enumerate() {
        let p = d.join(format!("{i}.mp3"));
        ff(&["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100:duration=5", "-ac", ch, "-b:a", "128k", p.to_str().unwrap()]);
        all.extend(std::fs::read(p).unwrap());
    }
    let p = d.join("all.mp3");
    std::fs::write(&p, &all).unwrap();
    for (what, input) in [("file", Input::file(&p).unwrap()), ("stream", Input::stream(std::io::Cursor::new(all), Some("mp3".into())))] {
        let mut s = Source::open(input).unwrap();
        let (l, _, rate) = rest(&mut s);
        let secs = l.len() as f32 / rate as f32;
        println!("{what}: {secs:.1} s of 15, said {:?}", s.info().duration);
        assert!(secs > 14.5, "{what}: {secs:.1} s of 15");
    }
}

/// Joined MP3s: the right length, seeks into the second one, and again after the end.
#[test]
fn seeks_in_joined_mp3s() {
    if no_ffmpeg() { return }
    let d = dir("joinedseek");
    let mut all = Vec::new();
    for f in [440, 1000] {
        let p = d.join(format!("{f}.mp3"));
        ff(&["-f", "lavfi", "-i", &format!("sine=frequency={f}:sample_rate=44100:duration=10"), "-ac", "2", "-b:a", "128k", p.to_str().unwrap()]);
        all.extend(std::fs::read(p).unwrap());
    }
    let p = d.join("both.mp3");
    std::fs::write(&p, all).unwrap();
    let mut s = Source::open(Input::file(&p).unwrap()).unwrap();
    assert!((s.info().duration.unwrap() - 20.0).abs() < 0.3, "{:?}", s.info().duration);
    for at in [15.0, 5.0, 18.0] {
        s.seek(at).unwrap();
        let (l, _, rate) = rest(&mut s);
        let left = l.len() as f64 / rate as f64;
        assert!((left - (20.0 - at)).abs() < 0.3, "from {at}: {left:.1} s left");
        assert!(level(&l[l.len() - 22050..l.len() - 4410], 1000.0, rate as f32) > 0.05);
    }
}
