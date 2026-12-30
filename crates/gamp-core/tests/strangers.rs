//! Files as strangers make them, for the chapter and CUE readers.
use std::time::{Duration, Instant};

fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&((body.len() + 8) as u32).to_be_bytes()[..], kind, body].concat()
}

/// `n` ids in one tref/chap, and `n` / 8 tracks that aren't among them.
fn many_tracks(n: usize) -> Vec<u8> {
    let tref = bx(b"tref", &bx(b"chap", &vec![0xEE; n * 4]));
    let mut moov = bx(b"trak", &tref);
    let mut tkhd = [0u8; 16];
    tkhd[15] = 1;
    moov.extend(bx(b"trak", &bx(b"tkhd", &tkhd)).repeat(n / 8));
    [bx(b"ftyp", b"M4B \0\0\0\0"), bx(b"moov", &moov)].concat()
}

#[test]
fn a_chapter_track_list_does_not_take_forever() {
    let mut times = Vec::new();
    for n in [50_000, 100_000, 200_000, 400_000] {
        let p = std::env::temp_dir().join(format!("gamp-strange-{}.m4b", std::process::id()));
        let f = many_tracks(n);
        std::fs::write(&p, &f).unwrap();
        let t = Instant::now();
        gamp_core::chapters::read(&p);
        times.push((f.len(), t.elapsed()));
        let _ = std::fs::remove_file(&p);
    }
    println!("(bytes, time) {times:?}");
    assert!(times[3].1 < Duration::from_secs(1), "{times:?}");
}

#[test]
fn a_utf16_cue_sheet_opens() {
    let p = std::env::temp_dir().join(format!("gamp-strange-{}.cue", std::process::id()));
    let text = "FILE \"a.wav\" WAVE\r\nTRACK 01 AUDIO\r\nTITLE \"One\"\r\nINDEX 01 00:00:00\r\n";
    std::fs::write(&p, [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect::<Vec<u8>>()).unwrap();
    let n = gamp_core::cue::read(&p).unwrap().len();
    let _ = std::fs::remove_file(&p);
    assert_eq!(n, 1);
}
