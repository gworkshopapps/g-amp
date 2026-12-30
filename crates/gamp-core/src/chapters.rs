//! Chapters in audiobooks and podcasts: MP4/M4A/M4B (QuickTime chapter
//! tracks and Nero `chpl`) and MP3 (ID3v2 CHAP frames). Neither lofty nor
//! symphonia reads these, so the boxes and frames are walked here, with
//! every read bounds-checked: a broken file gives no chapters, never a panic.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub title: String,
    /// Seconds.
    pub start: f64,
}

const MAX_CHAPTERS: usize = 10_000;
/// A day-long audiobook's moov is a few MB; anything past this is junk.
const MAX_MOOV: u64 = 64 << 20;
const MAX_TAG: u64 = 64 << 20;
const MAX_TOP_BOXES: usize = 1_000;
const MAX_TITLE: usize = 1_024;

/// Sorted by start; empty when the file has none (or isn't readable).
pub fn read(path: &Path) -> Vec<Chapter> {
    let Ok(mut f) = std::fs::File::open(path) else { return Vec::new() };
    from_reader(&mut f)
}

fn from_reader<R: Read + Seek>(r: &mut R) -> Vec<Chapter> {
    let mut head = [0u8; 10];
    if r.read_exact(&mut head).is_err() {
        return Vec::new();
    }
    let mut chapters = if &head[..3] == b"ID3" { id3(r, &head) } else { mp4(r) };
    chapters.truncate(MAX_CHAPTERS);
    chapters.sort_by(|a, b| a.start.total_cmp(&b.start));
    chapters
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn be64(d: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(d.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

fn utf16(b: &[u8], big_endian: bool) -> String {
    let units = b.as_chunks::<2>().0.iter().map(|&c| if big_endian { u16::from_be_bytes(c) } else { u16::from_le_bytes(c) });
    char::decode_utf16(units).map(|c| c.unwrap_or('\u{FFFD}')).collect()
}

fn clean(s: &str) -> String {
    s.split('\0').next().unwrap_or("").trim().to_string()
}

// ---- MP4 ----

fn mp4<R: Read + Seek>(r: &mut R) -> Vec<Chapter> {
    let Some(moov) = top_level_moov(r) else { return Vec::new() };
    // Apple's own chapter track first; files from mp4v2 and friends carry
    // both, with the same chapters.
    let qt = chapter_track(r, &moov);
    if !qt.is_empty() {
        return qt;
    }
    find(&moov, &[b"udta", b"chpl"]).map(nero).unwrap_or_default()
}

/// The moov box's body. Only box headers are read on the way, so a big
/// mdat in front costs a seek, not a read.
fn top_level_moov<R: Read + Seek>(r: &mut R) -> Option<Vec<u8>> {
    let end = r.seek(SeekFrom::End(0)).ok()?;
    let mut pos = 0u64;
    for _ in 0..MAX_TOP_BOXES {
        if end.saturating_sub(pos) < 8 {
            return None;
        }
        r.seek(SeekFrom::Start(pos)).ok()?;
        let mut h = [0u8; 16];
        r.read_exact(&mut h[..8]).ok()?;
        let (header, size) = match be32(&h, 0)? {
            1 => {
                r.read_exact(&mut h[8..]).ok()?;
                (16, be64(&h, 8)?)
            }
            0 => (8, end - pos),
            s => (8, s as u64),
        };
        if size < header || size > end - pos {
            return None;
        }
        if &h[4..8] == b"moov" {
            let body = size - header;
            if body > MAX_MOOV {
                return None;
            }
            let mut buf = vec![0; body as usize];
            r.read_exact(&mut buf).ok()?;
            return Some(buf);
        }
        pos += size;
    }
    None
}

/// The boxes directly inside `data`, as (type, body). Stops at the first
/// one that doesn't fit.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let kind: [u8; 4] = data.get(4..8)?.try_into().ok()?;
        let (header, size) = match be32(data, 0)? {
            1 => (16, be64(data, 8)?),
            0 => (8, data.len() as u64),
            s => (8, s as u64),
        };
        if size < header as u64 || size > data.len() as u64 {
            data = &[];
            return None;
        }
        let (this, rest) = data.split_at(size as usize);
        data = rest;
        Some((kind, &this[header..]))
    })
}

/// The body of the first box along `path`.
fn find<'a>(data: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    let (first, rest) = path.split_first()?;
    let (_, body) = boxes(data).find(|(k, _)| k == *first)?;
    if rest.is_empty() { Some(body) } else { find(body, rest) }
}

/// Nero chapters: version, flags, then a count and (start in 100 ns,
/// u8 length, title) entries. Version 1 has 4 more bytes before the count;
/// ffmpeg reads the count as their last byte, mp4v2 writes it as a u32
/// there, and reading a u32 at 5 agrees with both.
fn nero(b: &[u8]) -> Vec<Chapter> {
    let (count, mut at) = match b.first() {
        Some(0) => (b.get(4).copied().unwrap_or(0) as usize, 5),
        Some(_) => (be32(b, 5).unwrap_or(0) as usize, 9),
        None => return Vec::new(),
    };
    let mut out = Vec::new();
    while out.len() < count.min(MAX_CHAPTERS) {
        let (Some(start), Some(&len)) = (be64(b, at), b.get(at + 8)) else { break };
        let Some(title) = b.get(at + 9..at + 9 + len as usize) else { break };
        out.push(Chapter { title: clean(&String::from_utf8_lossy(title)), start: start as f64 / 1e7 });
        at += 9 + len as usize;
    }
    out
}

/// A QuickTime chapter track: a text track some other track names in its
/// tref/chap, one sample per chapter.
fn chapter_track<R: Read + Seek>(r: &mut R, moov: &[u8]) -> Vec<Chapter> {
    let traks: Vec<&[u8]> = boxes(moov).filter(|(k, _)| k == b"trak").map(|(_, b)| b).collect();
    let ids: std::collections::HashSet<u32> = traks
        .iter()
        .filter_map(|t| find(t, &[b"tref", b"chap"]))
        .flat_map(|c| c.as_chunks::<4>().0.iter().map(|&x| u32::from_be_bytes(x)))
        .collect();
    if ids.is_empty() {
        return Vec::new();
    }
    for t in &traks {
        let id = find(t, &[b"tkhd"]).and_then(|h| if h.first() == Some(&1) { be32(h, 20) } else { be32(h, 12) });
        if !id.is_some_and(|id| ids.contains(&id)) {
            continue;
        }
        // tref/chap may also point at a picture track (chapter artwork).
        let handler = find(t, &[b"mdia", b"hdlr"]).and_then(|h| h.get(8..12));
        if handler != Some(b"text".as_slice()) && handler != Some(b"sbtl".as_slice()) {
            continue;
        }
        let chapters = text_samples(r, t).unwrap_or_default();
        if !chapters.is_empty() {
            return chapters;
        }
    }
    Vec::new()
}

// ponytail: the edit list (elst) is ignored; chapter tracks don't use one in practice.
fn text_samples<R: Read + Seek>(r: &mut R, trak: &[u8]) -> Option<Vec<Chapter>> {
    let mdia = find(trak, &[b"mdia"])?;
    let mdhd = find(mdia, &[b"mdhd"])?;
    let timescale = if mdhd.first() == Some(&1) { be32(mdhd, 20)? } else { be32(mdhd, 12)? };
    if timescale == 0 {
        return None;
    }
    let stbl = find(mdia, &[b"minf", b"stbl"])?;

    // When each sample starts.
    let stts = find(stbl, &[b"stts"])?;
    let mut starts = Vec::new();
    let mut t = 0u64;
    'runs: for i in 0..be32(stts, 4)? as usize {
        let (Some(count), Some(delta)) = (be32(stts, 8 + i * 8), be32(stts, 12 + i * 8)) else { break };
        for _ in 0..count {
            if starts.len() >= MAX_CHAPTERS {
                break 'runs;
            }
            starts.push(t);
            t = t.saturating_add(delta as u64);
        }
    }

    // How big each sample is.
    let stsz = find(stbl, &[b"stsz"])?;
    let fixed = be32(stsz, 4)?;
    let size = |i: usize| if fixed != 0 { Some(fixed) } else { be32(stsz, 12 + i * 4) };

    // Where each chunk is, and how many samples each holds.
    let chunks: Vec<u64> = if let Some(stco) = find(stbl, &[b"stco"]) {
        (0..be32(stco, 4)? as usize).map_while(|i| be32(stco, 8 + i * 4).map(u64::from)).take(MAX_CHAPTERS).collect()
    } else {
        let co64 = find(stbl, &[b"co64"])?;
        (0..be32(co64, 4)? as usize).map_while(|i| be64(co64, 8 + i * 8)).take(MAX_CHAPTERS).collect()
    };
    let stsc = find(stbl, &[b"stsc"])?;
    let runs: Vec<(u32, u32)> =
        (0..be32(stsc, 4)? as usize).map_while(|i| Some((be32(stsc, 8 + i * 12)?, be32(stsc, 12 + i * 12)?))).take(MAX_CHAPTERS).collect();

    // Each sample's file offset.
    let mut offsets = Vec::new();
    let mut run = 0;
    'chunks: for (c, &chunk) in chunks.iter().enumerate() {
        let number = c as u64 + 1;
        while runs.get(run + 1).is_some_and(|r| r.0 as u64 <= number) {
            run += 1;
        }
        let per_chunk = runs.get(run).filter(|r| r.0 as u64 <= number).map_or(0, |r| r.1);
        let mut at = chunk;
        for _ in 0..per_chunk {
            if offsets.len() >= starts.len() {
                break 'chunks;
            }
            let Some(s) = size(offsets.len()) else { break 'chunks };
            offsets.push((at, s));
            at = at.saturating_add(s as u64);
        }
    }

    let mut out = Vec::new();
    for (&start, &(at, len)) in starts.iter().zip(&offsets) {
        out.push(Chapter { title: sample_text(r, at, len).unwrap_or_default(), start: start as f64 / timescale as f64 });
    }
    Some(out)
}

/// A text sample: u16 length, then the text (UTF-8, or UTF-16 with a BOM).
fn sample_text<R: Read + Seek>(r: &mut R, at: u64, size: u32) -> Option<String> {
    if size < 2 {
        return None;
    }
    r.seek(SeekFrom::Start(at)).ok()?;
    let mut len = [0u8; 2];
    r.read_exact(&mut len).ok()?;
    let len = (u16::from_be_bytes(len) as usize).min(size as usize - 2).min(MAX_TITLE);
    let mut text = vec![0; len];
    r.read_exact(&mut text).ok()?;
    let s = match text.get(..2) {
        Some([0xFE, 0xFF]) => utf16(&text[2..], true),
        Some([0xFF, 0xFE]) => utf16(&text[2..], false),
        _ => String::from_utf8_lossy(&text).into_owned(),
    };
    Some(clean(&s))
}

// ---- ID3v2 ----

fn syncsafe(b: &[u8]) -> u32 {
    b.iter().take(4).fold(0, |n, &x| (n << 7) | (x & 0x7F) as u32)
}

fn unsync(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut prev = 0;
    for &c in b {
        if !(prev == 0xFF && c == 0) {
            out.push(c);
        }
        prev = c;
    }
    out
}

fn id3<R: Read>(r: &mut R, head: &[u8; 10]) -> Vec<Chapter> {
    let (major, flags) = (head[3], head[5]);
    // CHAP came with v2.3; v2.2 has none.
    if major != 3 && major != 4 {
        return Vec::new();
    }
    let size = (syncsafe(&head[6..10]) as u64).min(MAX_TAG);
    let mut tag = Vec::new();
    if r.take(size).read_to_end(&mut tag).is_err() {
        return Vec::new();
    }
    let tag_unsync = flags & 0x80 != 0;
    // v2.3 unsyncs the whole tag; v2.4 marks each frame.
    if major == 3 && tag_unsync {
        tag = unsync(&tag);
    }
    let mut body = tag.as_slice();
    if flags & 0x40 != 0 {
        // Extended header: v2.3's size leaves out its own 4 bytes, v2.4's doesn't.
        let skip = match major {
            3 => be32(body, 0).map(|n| n as usize + 4),
            _ => body.get(..4).map(|b| syncsafe(b) as usize),
        };
        body = skip.and_then(|n| body.get(n..)).unwrap_or(&[]);
    }
    frames(body, major, major == 4 && tag_unsync, b"CHAP")
        .iter()
        .filter_map(|f| chap(f, major))
        .collect()
}

fn valid_id(id: &[u8]) -> bool {
    id.iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// A v2.4 frame's size: syncsafe by the spec, but iTunes has written plain
/// u32s. Take whichever lands on the next frame (or the end).
fn size_v4(d: &[u8]) -> usize {
    let raw = be32(d, 4).unwrap_or(0) as usize;
    let safe = syncsafe(&d[4..8]) as usize;
    if d[4..8].iter().any(|b| b & 0x80 != 0) {
        return raw;
    }
    let lands = |n: usize| match d.get(10 + n..10 + n + 4) {
        Some(next) => next[0] == 0 || valid_id(next),
        None => 10 + n <= d.len(),
    };
    if lands(safe) || !lands(raw) { safe } else { raw }
}

/// The bodies of the frames called `want`, flags dealt with. Compressed
/// and encrypted frames are skipped.
fn frames(mut data: &[u8], major: u8, all_unsync: bool, want: &[u8; 4]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    while data.len() >= 10 && out.len() < MAX_CHAPTERS {
        // Padding, or junk.
        if !valid_id(&data[..4]) {
            break;
        }
        let size = if major == 4 { size_v4(data) } else { be32(data, 4).unwrap_or(0) as usize };
        if size > data.len() - 10 {
            break;
        }
        let (id, fmt) = (&data[..4], data[9]);
        let body = &data[10..10 + size];
        data = &data[10 + size..];
        if id != want {
            continue;
        }
        let (packed, grouped, unsynced, length) = if major == 4 {
            (fmt & 0x0C != 0, fmt & 0x40 != 0, fmt & 0x02 != 0 || all_unsync, fmt & 0x01 != 0)
        } else {
            (fmt & 0xC0 != 0, fmt & 0x20 != 0, false, false)
        };
        if packed {
            continue;
        }
        let skip = grouped as usize + if length { 4 } else { 0 };
        let Some(b) = body.get(skip..) else { continue };
        out.push(if unsynced { unsync(b) } else { b.to_vec() });
    }
    out
}

/// CHAP: element ID (NUL-ended), start ms, end ms, start and end byte
/// offsets, then subframes, TIT2 being the title.
fn chap(b: &[u8], major: u8) -> Option<Chapter> {
    let nul = b.iter().position(|&c| c == 0)?;
    let start_ms = be32(b, nul + 1)?;
    let subframes = b.get(nul + 17..).unwrap_or(&[]);
    let title = frames(subframes, major, false, b"TIT2").first().map(|t| text_frame(t)).unwrap_or_default();
    Some(Chapter { title, start: start_ms as f64 / 1000.0 })
}

/// A text frame: an encoding byte, then the text (first value only).
fn text_frame(b: &[u8]) -> String {
    let Some((&enc, s)) = b.split_first() else { return String::new() };
    let s = &s[..s.len().min(MAX_TITLE * 4)];
    let text = match enc {
        0 => s.iter().map(|&c| c as char).collect(),
        1 => match s.get(..2) {
            Some([0xFE, 0xFF]) => utf16(&s[2..], true),
            Some([0xFF, 0xFE]) => utf16(&s[2..], false),
            _ => utf16(s, false),
        },
        2 => utf16(s, true),
        _ => String::from_utf8_lossy(s).into_owned(),
    };
    clean(&text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(body);
        v
    }

    fn cat(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    fn ftyp() -> Vec<u8> {
        bx(b"ftyp", b"M4B \0\0\0\0M4B mp42isom")
    }

    fn chpl(entries: &[(u64, &str)]) -> Vec<u8> {
        let mut b = vec![1, 0, 0, 0, 0, 0, 0, 0, entries.len() as u8];
        for (start, title) in entries {
            b.extend_from_slice(&start.to_be_bytes());
            b.push(title.len() as u8);
            b.extend_from_slice(title.as_bytes());
        }
        bx(b"chpl", &b)
    }

    fn nero_file() -> Vec<u8> {
        let moov = bx(b"moov", &bx(b"udta", &chpl(&[(0, "Opening"), (615_000_000, "Part Two"), (12_000_000_000, "Ünd")])));
        cat(&[&ftyp(), &bx(b"free", &[0; 20]), &moov])
    }

    /// ftyp, mdat with the chapter text, then moov: an audio track whose
    /// tref/chap points at track 2, a picture track 3, the text track 2,
    /// and a Nero list that should lose to the track.
    fn quicktime_file(co64: bool) -> Vec<u8> {
        let mut s1 = 5u16.to_be_bytes().to_vec();
        s1.extend_from_slice(b"Intro");
        s1.extend_from_slice(&bx(b"encd", &[0, 0, 1, 0]));
        let mut s2 = 6u16.to_be_bytes().to_vec();
        s2.extend_from_slice(&[0xFE, 0xFF, 0, b'O', 0, b'k']);
        let mut s3 = 3u16.to_be_bytes().to_vec();
        s3.extend_from_slice(b"End");
        let samples = cat(&[&s1, &s2, &s3]);
        let ftyp = ftyp();
        let mdat_at = (ftyp.len() + 8) as u64;

        let full = |v: u8, rest: &[u8]| cat(&[&[v, 0, 0, 0], rest]);
        let tkhd = |id: u32| bx(b"tkhd", &full(0, &cat(&[&[0; 8], &id.to_be_bytes(), &[0; 60]])));
        let hdlr = |kind: &[u8; 4]| bx(b"hdlr", &full(0, &cat(&[&[0; 4], kind, &[0; 13]])));
        let mdhd = bx(b"mdhd", &full(0, &cat(&[&[0; 8], &600u32.to_be_bytes(), &[0; 8]])));
        let stts = bx(b"stts", &full(0, &cat(&[&2u32.to_be_bytes(), &1u32.to_be_bytes(), &3000u32.to_be_bytes(), &2u32.to_be_bytes(), &90_000u32.to_be_bytes()])));
        let sizes: Vec<u8> = [s1.len(), s2.len(), s3.len()].iter().flat_map(|n| (*n as u32).to_be_bytes()).collect();
        let stsz = bx(b"stsz", &full(0, &cat(&[&0u32.to_be_bytes(), &3u32.to_be_bytes(), &sizes])));
        // Chunk 1 holds two samples, chunk 2 one.
        let stsc = bx(b"stsc", &full(0, &cat(&[&2u32.to_be_bytes(), &[0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 1], &[0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0, 1]])));
        let chunk2 = mdat_at + (s1.len() + s2.len()) as u64;
        let offsets = if co64 {
            bx(b"co64", &full(0, &cat(&[&2u32.to_be_bytes(), &mdat_at.to_be_bytes(), &chunk2.to_be_bytes()])))
        } else {
            bx(b"stco", &full(0, &cat(&[&2u32.to_be_bytes(), &(mdat_at as u32).to_be_bytes(), &(chunk2 as u32).to_be_bytes()])))
        };
        let stbl = bx(b"stbl", &cat(&[&bx(b"stsd", &[0; 8]), &stts, &stsz, &stsc, &offsets]));
        let text = bx(b"trak", &cat(&[&tkhd(2), &bx(b"mdia", &cat(&[&mdhd, &hdlr(b"text"), &bx(b"minf", &stbl)]))]));
        let picture = bx(b"trak", &cat(&[&tkhd(3), &bx(b"mdia", &cat(&[&mdhd, &hdlr(b"vide")]))]));
        let audio = bx(b"trak", &cat(&[&tkhd(1), &bx(b"tref", &bx(b"chap", &cat(&[&3u32.to_be_bytes(), &2u32.to_be_bytes()])))]));
        let moov = bx(b"moov", &cat(&[&bx(b"mvhd", &[0; 100]), &audio, &picture, &text, &bx(b"udta", &chpl(&[(0, "Nero")]))]));
        cat(&[&ftyp, &bx(b"mdat", &samples), &moov])
    }

    fn id3_frame(major: u8, id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let n = body.len() as u32;
        let size = if major == 4 { [(n >> 21) as u8 & 0x7F, (n >> 14) as u8 & 0x7F, (n >> 7) as u8 & 0x7F, n as u8 & 0x7F] } else { n.to_be_bytes() };
        cat(&[id, &size, &[0, 0], body])
    }

    fn id3_file(major: u8) -> Vec<u8> {
        let title = |t: &str| id3_frame(major, b"TIT2", &cat(&[&[3], t.as_bytes(), &[0]]));
        let chap = |id: &str, start: u32, end: u32, sub: &[u8]| {
            id3_frame(major, b"CHAP", &cat(&[id.as_bytes(), &[0], &start.to_be_bytes(), &end.to_be_bytes(), &[0xFF; 8], sub]))
        };
        // UTF-16 with a BOM in the second chapter's title.
        let utf16_title = id3_frame(major, b"TIT2", &[1, 0xFF, 0xFE, b'T', 0, b'w', 0, b'o', 0, 0, 0]);
        let frames = cat(&[
            &title("The Episode"),
            // Bigger than 127 bytes, so syncsafe and plain sizes differ.
            &id3_frame(major, b"TXXX", &[b'x'; 300]),
            &chap("chp1", 61_500, 120_000, &utf16_title),
            &chap("chp0", 0, 61_500, &cat(&[&id3_frame(major, b"TPE1", &[0, b'A']), &title("One")])),
            &[0; 64],
        ]);
        let n = frames.len() as u32;
        let size = [(n >> 21) as u8 & 0x7F, (n >> 14) as u8 & 0x7F, (n >> 7) as u8 & 0x7F, n as u8 & 0x7F];
        cat(&[b"ID3", &[major, 0, 0], &size, &frames, &[0xFF, 0xFB, 0x90, 0x00]])
    }

    fn via_file(name: &str, bytes: &[u8]) -> Vec<Chapter> {
        let p = std::env::temp_dir().join(format!("gamp-chapters-{name}-{}", std::process::id()));
        std::fs::write(&p, bytes).unwrap();
        let c = read(&p);
        let _ = std::fs::remove_file(&p);
        c
    }

    fn pairs(c: &[Chapter]) -> Vec<(&str, f64)> {
        c.iter().map(|c| (c.title.as_str(), c.start)).collect()
    }

    #[test]
    fn nero_chapters() {
        let c = via_file("nero.m4b", &nero_file());
        assert_eq!(pairs(&c), [("Opening", 0.0), ("Part Two", 61.5), ("Ünd", 1200.0)]);
    }

    #[test]
    fn quicktime_chapter_track() {
        for co64 in [false, true] {
            let c = via_file(&format!("qt-{co64}.m4a"), &quicktime_file(co64));
            assert_eq!(pairs(&c), [("Intro", 0.0), ("Ok", 5.0), ("End", 155.0)], "co64: {co64}");
        }
    }

    #[test]
    fn id3_chap_frames() {
        for major in [3, 4] {
            let c = via_file(&format!("v2{major}.mp3"), &id3_file(major));
            assert_eq!(pairs(&c), [("One", 0.0), ("Two", 61.5)], "v2.{major}");
        }
    }

    #[test]
    fn itunes_plain_sizes_in_v24() {
        // v2.4 with plain u32 frame sizes, as iTunes writes.
        let mut f = id3_file(3);
        f[3] = 4;
        assert_eq!(pairs(&from_reader(&mut Cursor::new(f))), [("One", 0.0), ("Two", 61.5)]);
    }

    #[test]
    fn none_and_missing() {
        assert!(read(Path::new("/nowhere/at/all.m4b")).is_empty());
        assert!(from_reader(&mut Cursor::new(cat(&[&ftyp(), &bx(b"moov", &bx(b"mvhd", &[0; 100]))]))).is_empty());
        assert!(from_reader(&mut Cursor::new(b"fLaC\0\0\0\x22rest of a flac file".to_vec())).is_empty());
    }

    #[test]
    fn garbage_never_panics() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let goods = [nero_file(), quicktime_file(false), quicktime_file(true), id3_file(3), id3_file(4)];
        for good in &goods {
            // Every truncation.
            for n in 0..good.len() {
                from_reader(&mut Cursor::new(good[..n].to_vec()));
            }
            // Random byte damage, a few bytes at a time.
            for _ in 0..2_000 {
                let mut bad = good.clone();
                for _ in 0..1 + rand() % 4 {
                    let i = rand() as usize % bad.len();
                    bad[i] = rand() as u8;
                }
                from_reader(&mut Cursor::new(bad));
            }
        }
        // Pure noise behind each header.
        for _ in 0..2_000 {
            let len = (rand() % 600) as usize;
            let noise: Vec<u8> = (0..len).map(|_| rand() as u8).collect();
            for head in [&b""[..], b"ID3\x03\x00\x00\x00\x00\x04\x00", b"ID3\x04\x00\xC0\x00\x00\x04\x00", b"\0\0\0\x10ftypM4B ", b"\0\0\x02\x00moov"] {
                from_reader(&mut Cursor::new(cat(&[head, &noise])));
            }
        }
        // Huge claimed sizes.
        for bad in [
            cat(&[&[0, 0, 0, 1], b"moov", &u64::MAX.to_be_bytes()]),
            cat(&[&[0xFF; 4], b"moov", &[0; 32]]),
            cat(&[b"ID3\x04\x00\x00\x7F\x7F\x7F\x7F", b"CHAP\x7F\x7F\x7F\x7F\0\0"]),
        ] {
            assert!(from_reader(&mut Cursor::new(bad)).is_empty());
        }
    }
}
