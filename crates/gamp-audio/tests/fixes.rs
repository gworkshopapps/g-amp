//! A second look at the fixes of December 30, 2026: what they missed or broke.
use gamp_audio::Input;
use gamp_audio::decode::Source;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn made(name: &str, args: &[&str], secs: u32) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-fixes-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join(name);
    let src = format!("sine=frequency=440:sample_rate=44100:duration={secs}");
    let o = std::process::Command::new("ffmpeg").args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", &src, "-ac", "2"]).args(args).arg(&p).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    p
}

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

fn open(p: &std::path::Path) -> anyhow::Result<Source> { Source::open(Input::file(p)?) }

/// A download with a hole (a torrent or a rescue tool leaves zeros): 8 of 40 s are gone.
#[test]
fn a_hole_does_not_end_the_song() {
    let mut bad = Vec::new();
    for (name, codec) in [("h.mp3", vec!["-b:a", "128k"]), ("h.flac", vec![]), ("h.aac", vec!["-c:a", "aac"]), ("h_aac.m4a", vec!["-c:a", "aac"]), ("h_alac.m4a", vec!["-c:a", "alac"])] {
        for fill in [0u8, 0x55, 0xff] {
            let p = made(name, &codec, 40);
            let mut f = std::fs::read(&p).unwrap();
            let n = f.len();
            f[n * 4 / 10..n * 6 / 10].fill(fill);
            std::fs::write(&p, f).unwrap();
            let (secs, how) = left(&mut open(&p).unwrap());
            println!("{name} {fill:#x}: {secs:.1} s of 40, {how:?}");
            if secs < 30.0 { bad.push(format!("{name} {fill:#x}: {secs:.1} s of 40, {how:?}")) }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// One damaged spot, then the slider moved past it.
#[test]
fn the_slider_goes_past_a_damaged_spot() {
    let mut bad = Vec::new();
    for (name, codec) in [("s.mp3", vec!["-b:a", "128k"]), ("s.flac", vec![]), ("s.aac", vec!["-c:a", "aac"]), ("s_aac.m4a", vec!["-c:a", "aac"]), ("s_alac.m4a", vec!["-c:a", "alac"]), ("s.ogg", vec!["-c:a", "vorbis", "-strict", "-2"])] {
        let p = made(name, &codec, 20);
        let whole = std::fs::read(&p).unwrap();
        let (mut fails, mut why) = (0, String::new());
        for i in 0..40usize {
            // A piece of the file is missing (10 to 1000 bytes), so a frame goes on in the middle of another.
            let at = whole.len() / 4 + i * 137;
            let mut f = whole.clone();
            if name.ends_with(".aac") { f.drain(at..at + 10 + i * 23); } else { f[at..at + 64].fill(0x55); }
            std::fs::write(&p, f).unwrap();
            let Ok(mut s) = open(&p) else { continue };
            let plays = left(&mut open(&p).unwrap());
            assert!(plays.0 > 17.0, "control: plays through: {plays:?}");
            if let Err(e) = s.seek(15.0) { fails += 1; why = e.to_string(); }
        }
        println!("{name}: {fails} of 40 seeks fail: {why}");
        if fails > 0 { bad.push(format!("{name}: {fails} of 40 seeks fail: {why}")) }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// Counts the jumps that leave what an HTTP source has in hand (stream.rs: 256 KB ahead), each a new request.
struct Far { data: Arc<Vec<u8>>, base: u64, read: u64, pos: u64, jumps: Arc<Mutex<Vec<u64>>> }
impl std::io::Read for Far {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = b.len().min(self.data.len().saturating_sub(self.pos as usize));
        b[..n].copy_from_slice(&self.data[self.pos as usize..self.pos as usize + n]);
        self.pos += n as u64;
        self.read = self.read.max(self.pos);
        Ok(n)
    }
}
impl std::io::Seek for Far {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        let t = match to { std::io::SeekFrom::Start(n) => n as i64, std::io::SeekFrom::Current(d) => self.pos as i64 + d, std::io::SeekFrom::End(d) => self.data.len() as i64 + d } as u64;
        if t < self.base || t > self.read + (256 << 10) { self.jumps.lock().unwrap().push(t); self.base = t; self.read = t; }
        self.pos = t;
        Ok(t)
    }
}
impl symphonia::core::io::MediaSource for Far {
    fn is_seekable(&self) -> bool { true }
    fn byte_len(&self) -> Option<u64> { Some(self.data.len() as u64) }
}

/// An MP3 with a 1 MB cover from a server.
#[test]
fn a_song_with_a_big_cover_needs_no_more_requests() {
    let p = made("cover.mp3", &["-b:a", "128k", "-id3v2_version", "0"], 60);
    let n = 1_000_000u32;
    let mut v = b"ID3\x03\0\0".to_vec();
    v.extend([(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127]);
    v.extend(b"APIC"); v.extend((n - 10).to_be_bytes()); v.extend(b"\0\0\0image/jpeg\0\x03\0");
    v.resize(10 + n as usize, 0x55);
    v.extend(std::fs::read(&p).unwrap());
    let jumps = Arc::new(Mutex::new(Vec::new()));
    let far = Far { data: Arc::new(v), base: 0, read: 0, pos: 0, jumps: jumps.clone() };
    let mut s = Source::open(Input::Media { source: Box::new(far), ext: Some("mp3".into()), duration: Some(60.0), fragmented: false, start: 0.0, reopen: None }).unwrap();
    let mut b = Vec::new();
    s.next(&mut b).unwrap();
    let j = jumps.lock().unwrap().clone();
    println!("requests after the first: {} {j:?}", j.len());
    let probing = j.iter().filter(|t| **t == 1_000_010).count();
    assert_eq!(probing, 0, "{} more requests before the first sound, to {j:?}", j.len());
}

/// ADPCM's other kinds, and a long one.
#[test]
fn probe_adpcm() {
    for (name, codec) in [("q.caf", "adpcm_ima_qt"), ("q.aiff", "adpcm_ima_qt"), ("q.wav", "adpcm_ima_wav")] {
        let p = made(name, &["-c:a", codec], 20);
        match open(&p) {
            Err(e) => println!("{name}: doesn't open: {e}"),
            Ok(mut s) => { let r = s.seek(5.0).map_err(|e| e.to_string()); let (d, l) = (s.info().duration, left(&mut s)); println!("{name}: {d:?} seek {r:?}, then {l:?}") }
        }
    }
    let p = made("long.wav", &["-c:a", "adpcm_ima_wav"], 3600);
    let mut s = open(&p).unwrap();
    let t = std::time::Instant::now();
    s.seek(3500.0).unwrap();
    s.next(&mut Vec::new()).unwrap();
    println!("an hour's: {:?} to the first sound (debug build)", t.elapsed());
}

/// Ogg cut short: Opus, FLAC, one damaged page, a radio recording begun in the middle of a programme.
#[test]
fn ogg_lengths() {
    let vorbis = ["-c:a", "vorbis", "-strict", "-2"];
    let mut bad = Vec::new();
    for (name, args) in [("v.ogg", vorbis.to_vec()), ("o.opus", vec!["-c:a", "libopus"]), ("f.oga", vec!["-c:a", "flac"]), ("r.ogg", [&vorbis[..], &["-output_ts_offset", "3600"]].concat())] {
        let p = made(name, &args, 60);
        let whole = std::fs::read(&p).unwrap();
        for how in ["whole", "cut", "damaged"] {
            let mut f = whole.clone();
            match how { "cut" => f.truncate(whole.len() * 7 / 10), "damaged" => { let m = f.len() / 2; f[m..m + 64].fill(0x55) } _ => {} }
            std::fs::write(&p, f).unwrap();
            let Ok(mut s) = open(&p) else { println!("{name} {how}: doesn't open"); continue };
            let d = s.info().duration;
            let there = left(&mut open(&p).unwrap()).0;
            let sk = s.seek(30.0).map_err(|e| e.to_string());
            let after = left(&mut s);
            println!("{name} {how}: length {d:?}, {there:.1} s there, seek to 30 {sk:?} then {after:?}");
            // Begun in the middle of a programme and cut short: no length, as before, but none made up.
            if name == "r.ogg" && how != "whole" && d.is_none() { continue }
            if d.is_none_or(|d| (d - there).abs() > 3.0) || sk.is_err() || (after.0 - (there - 30.0)).abs() > 1.0 { bad.push(format!("{name} {how}: length {d:?}, {there:.1} s there, seek to 30 {sk:?} then {:.1} s", after.0)) }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Radio in other formats, connected again (Ogg begins with its headers anew).
#[test]
fn probe_radio_reconnects() {
    let mut bad = Vec::new();
    for (name, args, fresh) in [("r.mp3", vec!["-b:a", "128k"], false), ("r.aac", vec!["-c:a", "aac"], false), ("rv.ogg", vec!["-c:a", "vorbis", "-strict", "-2"], true), ("ro.opus", vec!["-c:a", "libopus"], true), ("rf.oga", vec!["-c:a", "flac"], true)] {
        let f = std::fs::read(made(name, &args, 20)).unwrap();
        let (mut ends, mut why) = (0, String::new());
        for i in 0..60usize {
            let mut all = f[..f.len() / 4 + i * 137].to_vec();
            all.extend(if fresh { &f[..] } else { &f[f.len() / 4 + i * 211..] });
            let (secs, how) = left(&mut Source::open(Input::stream(std::io::Cursor::new(all), name.rsplit('.').next().map(Into::into))).unwrap());
            if how.is_some() || secs < 17.0 { ends += 1; why = format!("{secs:.1} s, {how:?}"); }
        }
        println!("{name}: {ends} of 60 end it: {why}");
        if ends > 0 { bad.push(format!("{name}: {ends} of 60: {why}")) }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The tagged m4a: the slider, too.
#[test]
fn probe_tagged_m4a_seeks() {
    for flags in [vec!["-c:a", "aac"], vec!["-c:a", "aac", "-movflags", "+faststart"], vec!["-c:a", "aac", "-movflags", "+frag_keyframe+empty_moov"]] {
        let p = made("t.m4a", &flags, 20);
        let mut f = b"ID3\x03\0\0\0\0\0\x0a\0\0\0\0\0\0\0\0\0\0".to_vec();
        f.extend(std::fs::read(&p).unwrap());
        std::fs::write(&p, f).unwrap();
        let mut s = open(&p).unwrap();
        let r = s.seek(5.0).map_err(|e| e.to_string());
        let (d, l) = (s.info().duration, left(&mut s));
        println!("{flags:?}: {d:?} {r:?} {l:?}");
    }
}
