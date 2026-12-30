//! Changes single fields in a music file's tag and copies every other byte as
//! it is. The tag library writes a whole tag anew, and on the way loses what it
//! doesn't know or has room for once (a second artist in an M4A, a second cover).
//!
//! MP3 (ID3v2.3 and 2.4), FLAC and MP4/M4A. For anything unusual in one of those,
//! and for other files, `splices` gives None and the library does it.

use std::io::{Error, Read, Result, Seek, SeekFrom, Write};
use std::path::Path;

/// The fields, as File Info numbers them.
pub const TITLE: usize = 0;
pub const ARTIST: usize = 1;
pub const ALBUM: usize = 2;
pub const YEAR: usize = 3;
pub const TRACK: usize = 4;
pub const GENRE: usize = 5;
pub const COMMENT: usize = 6;

/// A changed field and its new text (empty: it goes).
pub type Change = (usize, String);

/// `len` bytes at `at` become `new`.
struct Splice {
    at: u64,
    len: u64,
    new: Vec<u8>,
}

/// Writes `from` with the changes to `to`. False: this file isn't for here.
/// `mpeg`: it's an MP3 (an ID3 tag can stand before a FLAC too, which goes by its own).
pub fn write(from: &Path, to: &Path, changes: &[Change], mpeg: bool) -> Result<bool> {
    let mut f = std::fs::File::open(from)?;
    let Some(mut all) = splices(&mut f, changes, mpeg)? else { return Ok(false) };
    all.sort_by_key(|s| s.at);
    let mut out = std::io::BufWriter::new(std::fs::File::create(to)?);
    let mut at = 0;
    for s in all {
        f.seek(SeekFrom::Start(at))?;
        std::io::copy(&mut (&mut f).take(s.at - at), &mut out)?;
        out.write_all(&s.new)?;
        at = s.at + s.len;
    }
    f.seek(SeekFrom::Start(at))?;
    std::io::copy(&mut f, &mut out)?;
    out.flush()?;
    Ok(true)
}

fn splices(f: &mut std::fs::File, changes: &[Change], mpeg: bool) -> Result<Option<Vec<Splice>>> {
    let mut head = [0u8; 10];
    f.read_exact(&mut head)?;
    match &head {
        [b'I', b'D', b'3', 3 | 4, _, 0, ..] if mpeg => id3(f, &head, changes),
        [b'f', b'L', b'a', b'C', ..] => flac(f, changes),
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => mp4(f, changes),
        [b'R', b'I', b'F', b'F', ..] => chunked(f, true, changes),
        [b'F', b'O', b'R', b'M', ..] => chunked(f, false, changes),
        _ => Ok(None),
    }
}

/// Everything in a file's tags but the entries of the changed fields, and all
/// that isn't tag or sound: what must be the same after a save. None: it can't
/// be told, and so nothing may be written.
pub fn rest(path: &Path, changes: &[Change], mpeg: bool) -> Result<Option<Vec<Vec<u8>>>> {
    let changed = |f: usize| changes.iter().any(|c| c.0 == f);
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mut head = vec![0u8; 12.min(len as usize)];
    f.read_exact(&mut head)?;
    let names = |field: usize, all: &[(usize, &[&[u8]])]| all.iter().filter(|(x, _)| *x == field).flat_map(|(_, n)| n.iter().map(|n| n.to_vec())).collect::<Vec<_>>();
    let gone = |all: &[(usize, &[&[u8]])]| (0..7).filter(|f| changed(*f)).flat_map(|f| names(f, all)).collect::<Vec<_>>();
    let mut out = Vec::new();
    match &head[..] {
        [b'I', b'D', b'3', 3 | 4, _, 0, ..] if mpeg => {
            let size = head[6..10].iter().fold(0u64, |n, b| n << 7 | u64::from(b & 0x7f));
            let tag = read(&mut f, 0, 10 + size)?;
            let Some(list) = other_frames(&tag, &changed) else { return Ok(None) };
            out.extend(list);
        }
        [b'R', b'I', b'F', b'F', ..] | [b'F', b'O', b'R', b'M', ..] => {
            let le = head[0] == b'R';
            let Some(list) = chunks(&mut f, le)? else { return Ok(None) };
            out.push(head[8..].to_vec());
            for (name, at, n) in list {
                match &name {
                    b"data" | b"SSND" => {}
                    n4 if is_id3(n4) => {
                        let tag = read(&mut f, at + 8, n)?;
                        let Some(list) = other_frames(&tag, &changed) else { return Ok(None) };
                        out.extend(list);
                    }
                    _ => out.push([&name[..], &read(&mut f, at + 8, n)?].concat()),
                }
            }
        }
        // No tag in front: nothing to lose there.
        [b'I', b'D', b'3', ..] => return Ok(None),
        _ if mpeg => {}
        [b'f', b'L', b'a', b'C', ..] => {
            let mut at = 4;
            loop {
                let h = read(&mut f, at, 4)?;
                let n = u64::from(be32(&h) & 0xff_ffff);
                let body = read(&mut f, at + 4, n)?;
                if h[0] & 0x7f == 4 {
                    let Some(list) = pieces(&body) else { return Ok(None) };
                    let gone = gone(&[(TITLE, &[b"TITLE"]), (ARTIST, &[b"ARTIST"]), (ALBUM, &[b"ALBUM"]), (YEAR, &[b"YEAR", b"DATE"]), (TRACK, &[b"TRACKNUMBER", b"TRACKNUM", b"TRACKTOTAL", b"TOTALTRACKS"]), (GENRE, &[b"GENRE"]), (COMMENT, &[b"COMMENT"])]);
                    out.extend(list.into_iter().filter(|c| !gone.contains(&c.split(|b| *b == b'=').next().unwrap_or_default().to_ascii_uppercase())));
                } else {
                    out.push([&[h[0] & 0x7f][..], &body].concat());
                }
                at += 4 + n;
                if h[0] & 0x80 != 0 {
                    break;
                }
            }
        }
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => {
            let mut at = 0;
            while at + 8 <= len {
                let h = read(&mut f, at, 16.min(len - at))?;
                let n = match be32(&h) {
                    0 => len - at,
                    1 if h.len() == 16 => u64::from_be_bytes(h[8..].try_into().expect("eight")),
                    n => u64::from(n),
                };
                if n < 8 || n > len - at {
                    return Ok(None);
                }
                match &h[4..8] {
                    b"mdat" | b"free" => {}
                    b"moov" => {
                        let b = read(&mut f, at, n)?;
                        let gone = gone(&[(TITLE, &[b"\xa9nam"]), (ARTIST, &[b"\xa9ART"]), (ALBUM, &[b"\xa9alb"]), (YEAR, &[b"\xa9day"]), (TRACK, &[b"trkn"]), (GENRE, &[b"\xa9gen", b"gnre"]), (COMMENT, &[b"\xa9cmt"])]);
                        if leaves(&b, 8, b.len(), &gone, &mut out).is_none() {
                            return Ok(None);
                        }
                    }
                    _ => out.push(read(&mut f, at, n.min(1 << 20))?),
                }
                at += n;
            }
        }
        // Ogg: what the library finds, by the file's own kind of tag.
        _ => {
            use lofty::{ogg::OggPictureStorage, prelude::*};
            let file = gamp_core::library::read_tags(path).map_err(Error::other)?;
            let how = lofty::config::ParseOptions::new();
            f.seek(SeekFrom::Start(0))?;
            let tag = match file.file_type() {
                lofty::file::FileType::Vorbis => lofty::ogg::VorbisFile::read_from(&mut f, how).map_err(Error::other)?.vorbis_comments().clone(),
                lofty::file::FileType::Opus => lofty::ogg::OpusFile::read_from(&mut f, how).map_err(Error::other)?.vorbis_comments().clone(),
                // (Nothing in it but what the box shows: nothing else to lose.)
                _ if file.tags().iter().all(|t| t.item_count() == 0 && t.picture_count() == 0) => return Ok(Some(out)),
                _ => return Ok(None),
            };
            let gone = gone(&[(TITLE, &[b"TITLE"]), (ARTIST, &[b"ARTIST"]), (ALBUM, &[b"ALBUM"]), (YEAR, &[b"YEAR", b"DATE"]), (TRACK, &[b"TRACKNUMBER", b"TRACKNUM", b"TRACKTOTAL", b"TOTALTRACKS"]), (GENRE, &[b"GENRE"]), (COMMENT, &[b"COMMENT"])]);
            out.extend(tag.items().filter(|(k, _)| !gone.contains(&k.to_ascii_uppercase().into_bytes())).map(|(k, v)| format!("{k}={v}").into_bytes()));
            out.extend(tag.pictures().iter().map(|(p, _)| p.data().to_vec()));
        }
    }
    // (In no order: a new entry may come first.)
    out.sort();
    Ok(Some(out))
}

/// An ID3 tag's frames but those of the changed fields, and its version.
fn other_frames(tag: &[u8], changed: &dyn Fn(usize) -> bool) -> Option<Vec<Vec<u8>>> {
    let size = tag.get(6..10)?.iter().fold(0, |n, b| n << 7 | usize::from(b & 0x7f));
    let ([b'I', b'D', b'3', v @ (3 | 4), _, 0], body) = (tag.get(..6)?, tag.get(10..10 + size)?) else { return None };
    let list = (*v == 4).then(|| frames(body, false)).flatten().or_else(|| frames(body, true))?;
    let field = |id: &[u8; 4], b: &[u8]| match id {
        b"TIT2" => Some(TITLE),
        b"TPE1" => Some(ARTIST),
        b"TALB" => Some(ALBUM),
        b"TYER" | b"TDRC" => Some(YEAR),
        b"TRCK" => Some(TRACK),
        b"TCON" => Some(GENRE),
        b"COMM" if plain_comment(b) => Some(COMMENT),
        _ => None,
    };
    let mut out: Vec<Vec<u8>> = list.into_iter().filter(|(id, b)| !field(id, b).is_some_and(changed)).map(|x| x.1).collect();
    if !out.is_empty() {
        out.push(vec![*v]);
    }
    Some(out)
}

/// The comments in a Vorbis comment block.
fn pieces(b: &[u8]) -> Option<Vec<Vec<u8>>> {
    let word = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize);
    let mut at = 4 + word(0)?;
    let n = word(at)?;
    at += 4;
    let mut out = Vec::new();
    for _ in 0..n {
        let l = word(at)?;
        out.push(b.get(at + 4..(at + 4).checked_add(l)?)?.to_vec());
        at += 4 + l;
    }
    Some(out)
}

/// The boxes of an MP4's index with nothing in them but contents. Not the
/// places of the music (the sound is compared by itself) and not free room.
fn leaves(b: &[u8], from: usize, to: usize, gone: &[Vec<u8>], out: &mut Vec<Vec<u8>>) -> Option<()> {
    for (kind, at, end) in boxes(b, from, to)? {
        match &kind {
            b"trak" | b"mdia" | b"minf" | b"stbl" | b"udta" | b"ilst" => leaves(b, at + 8, end, gone, out)?,
            b"meta" => leaves(b, at + if b.get(at + 12..at + 16)? == b"hdlr" { 8 } else { 12 }, end, gone, out)?,
            b"stco" | b"co64" | b"free" => {}
            _ if gone.iter().any(|g| g[..] == kind) => {}
            _ => out.push(b[at..end].to_vec()),
        }
    }
    Some(())
}

fn read(f: &mut std::fs::File, at: u64, len: u64) -> Result<Vec<u8>> {
    let mut b = Vec::new();
    f.seek(SeekFrom::Start(at))?;
    f.take(len).read_to_end(&mut b)?;
    if b.len() as u64 == len { Ok(b) } else { Err(Error::other("the file ends in the middle of its tag")) }
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// "3", "3/9", "3 of 9": the numbers.
pub fn track(v: &str) -> Option<(u32, Option<u32>)> {
    let mut n = v.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().ok());
    Some((n.next()??, n.next().flatten()))
}

pub fn track_text(v: &str) -> String {
    match track(v) {
        Some((n, Some(of))) => format!("{n}/{of}"),
        Some((n, None)) => n.to_string(),
        None => String::new(),
    }
}

/// A new year in an old date, whose month and day stay ("2001-05-03").
fn dated(old: &str, year: &str) -> String {
    match old.get(4..) {
        Some(rest) if rest.starts_with('-') && old.as_bytes()[..4].iter().all(u8::is_ascii_digit) && !year.is_empty() => format!("{year}{rest}"),
        _ => year.to_owned(),
    }
}

// ---- ID3v2 ---------------------------------------------------------------

type Frame = ([u8; 4], Vec<u8>);

/// The frames, whole. `plain`: their sizes are ordinary numbers (2.3, and
/// what some programs wrongly write in 2.4). None: it doesn't add up.
fn frames(b: &[u8], plain: bool) -> Option<Vec<Frame>> {
    let (mut at, mut out) = (0, Vec::new());
    while at + 10 <= b.len() && b[at] != 0 {
        let id: [u8; 4] = b[at..at + 4].try_into().ok()?;
        let size = &b[at + 4..at + 8];
        if !id.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) || !plain && size.iter().any(|x| x & 0x80 != 0) {
            return None;
        }
        let n = 10 + if plain { be32(size) as usize } else { size.iter().fold(0, |n, x| n << 7 | usize::from(*x)) };
        out.push((id, b.get(at..at.checked_add(n)?)?.to_vec()));
        at += n;
    }
    b[at..].iter().all(|x| *x == 0).then_some(out)
}

fn text_of(body: &[u8]) -> String {
    let Some((kind, t)) = body.split_first() else { return String::new() };
    match kind {
        0 => t.iter().map(|b| *b as char).collect(),
        1 => encoding_rs::UTF_16LE.decode(t).0.into_owned(),
        2 => encoding_rs::UTF_16BE.decode(t).0.into_owned(),
        _ => String::from_utf8_lossy(t).into_owned(),
    }
}

/// `text` as ID3 writes it, behind the byte that says how: `before` it (a
/// comment's language), and after that an empty description, if it has one.
fn id3_text(version: u8, text: &str, before: Option<&[u8]>) -> Vec<u8> {
    let utf16 = |t: &str| [0xff, 0xfe].into_iter().chain(t.encode_utf16().flat_map(u16::to_le_bytes)).collect::<Vec<u8>>();
    let (kind, none, text) = match version {
        _ if text.is_ascii() => (0u8, vec![0], text.as_bytes().to_vec()),
        4 => (3, vec![0], text.as_bytes().to_vec()),
        _ => (1, vec![0xff, 0xfe, 0, 0], utf16(text)),
    };
    match before {
        Some(b) => [&[kind][..], b, &none, &text].concat(),
        None => [&[kind][..], &text].concat(),
    }
}

/// Whether a COMM frame is the plain comment (the others have a description:
/// iTunes keeps its volume there).
fn plain_comment(frame: &[u8]) -> bool {
    match (frame.get(10), frame.get(14..)) {
        (Some(0 | 3), Some(d)) => d.first() == Some(&0),
        (Some(_), Some(d)) => d.starts_with(&[0, 0]) || d.starts_with(&[0xff, 0xfe, 0, 0]) || d.starts_with(&[0xfe, 0xff, 0, 0]),
        _ => false,
    }
}

fn id3(f: &mut std::fs::File, head: &[u8; 10], changes: &[Change]) -> Result<Option<Vec<Splice>>> {
    let size = head[6..].iter().fold(0u64, |n, b| n << 7 | u64::from(b & 0x7f));
    let old = read(f, 0, 10 + size)?;
    Ok(id3_tag(&old, changes).map(|new| vec![Splice { at: 0, len: old.len() as u64, new }]))
}

/// A whole ID3 tag with the changes.
fn id3_tag(old: &[u8], changes: &[Change]) -> Option<Vec<u8>> {
    let (head, version) = (old.get(..10)?, old[3]);
    let size = head[6..].iter().fold(0, |n, b| n << 7 | usize::from(b & 0x7f));
    let body = old.get(10..10 + size)?;
    if !matches!(head, [b'I', b'D', b'3', 3 | 4, _, 0, ..]) {
        return None;
    }
    let tries: &[bool] = if version == 3 { &[true] } else { &[false, true] };
    let Some((mut list, plain)) = tries.iter().find_map(|p| Some((frames(body, *p)?, *p))) else { return None };
    let make = |id: &[u8; 4], body: Vec<u8>| -> Frame {
        let n = body.len() as u32;
        let size = if plain { n.to_be_bytes() } else { [(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127] };
        (*id, [&id[..], &size, &[0, 0], &body].concat())
    };
    for (field, v) in changes {
        let ids: &[&[u8; 4]] = match *field {
            TITLE => &[b"TIT2"],
            ARTIST => &[b"TPE1"],
            ALBUM => &[b"TALB"],
            YEAR if version == 3 => &[b"TYER", b"TDRC"],
            YEAR => &[b"TDRC", b"TYER"],
            TRACK => &[b"TRCK"],
            GENRE => &[b"TCON"],
            _ => &[b"COMM"],
        };
        let is_it = |(id, frame): &Frame| ids.contains(&id) && (*field != COMMENT || plain_comment(frame));
        let v = if *field == TRACK { track_text(v) } else { v.clone() };
        if v.is_empty() {
            list.retain(|x| !is_it(x));
            continue;
        }
        let new = |old: Option<&Frame>| {
            let was = old.map(|(_, b)| text_of(&b[10..])).unwrap_or_default();
            let id = old.map_or(ids[0], |(id, _)| id);
            match *field {
                COMMENT => make(id, id3_text(version, &v, Some(old.map_or(&b"eng"[..], |(_, b)| &b[11..14])))),
                YEAR if id == b"TDRC" => make(id, id3_text(version, &dated(&was, &v), None)),
                // 2.4 keeps several in one frame: the first one was shown.
                _ if version == 4 => match was.trim_end_matches('\0').split_once('\0') {
                    Some((_, more)) => make(id, id3_text(version, &format!("{v}\0{more}"), None)),
                    None => make(id, id3_text(version, &v, None)),
                },
                _ => make(id, id3_text(version, &v, None)),
            }
        };
        match list.iter().position(is_it) {
            None => list.push(new(None)),
            Some(_) if *field == YEAR => list.iter_mut().filter(|x| is_it(x)).for_each(|x| *x = new(Some(x))),
            Some(i) => list[i] = new(Some(&list[i])),
        }
    }
    let mut tag: Vec<u8> = list.into_iter().flat_map(|(_, b)| b).collect();
    // The same size when it fits, else with some room for the next time.
    let n = if tag.len() <= size { size } else { (tag.len() + 1025) & !1 };
    tag.resize(n, 0);
    if n >= 1 << 28 {
        return None;
    }
    let size = [(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127];
    Some([&head[..6], &size, &tag].concat())
}

// ---- WAV and AIFF: an ID3 tag in a chunk of its own ------------------------

/// The chunks: name, where each begins, and how long its contents are. `le`: WAV.
/// None: it doesn't add up to the file's length.
fn chunks(f: &mut std::fs::File, le: bool) -> Result<Option<Vec<([u8; 4], u64, u64)>>> {
    let len = f.metadata()?.len();
    let word = |b: &[u8]| u64::from(if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { be32(b) });
    let said = word(&read(f, 4, 4)?) + 8;
    let (mut at, mut out) = (12, Vec::new());
    while at + 8 <= len {
        let h = read(f, at, 8)?;
        let n = word(&h[4..]);
        if at + 8 + n > len {
            return Ok(None);
        }
        out.push((h[..4].try_into().expect("four"), at, n));
        at += 8 + n + (n & 1);
    }
    // (The last one's filling byte is left out at times.)
    Ok((said == len && (at == len || at == len + 1)).then_some(out))
}

fn is_id3(name: &[u8; 4]) -> bool {
    name.eq_ignore_ascii_case(b"id3 ")
}

fn chunked(f: &mut std::fs::File, le: bool, changes: &[Change]) -> Result<Option<Vec<Splice>>> {
    let len = f.metadata()?.len();
    let Some(list) = chunks(f, le)? else { return Ok(None) };
    let (name, at, old, whole) = match list.iter().filter(|c| is_id3(&c.0)).collect::<Vec<_>>()[..] {
        [] => (*b"ID3 ", len, b"ID3\x03\0\0\0\0\0\0".to_vec(), 0),
        [c] => (c.0, c.1, read(f, c.1 + 8, c.2)?, (8 + c.2 + (c.2 & 1)).min(len - c.1)),
        _ => return Ok(None),
    };
    let Some(new) = id3_tag(&old, changes) else { return Ok(None) };
    // (Made of an even number of bytes; only an odd one that was there keeps its filling.)
    let fill = vec![0; new.len() & 1];
    let word = |n: u64| u32::try_from(n).ok().map(|n| if le { n.to_le_bytes() } else { n.to_be_bytes() });
    let before = if whole == 0 { vec![0; len as usize & 1] } else { Vec::new() };
    let new = [&before[..], &name, &word(new.len() as u64).expect("a tag is small"), &new, &fill].concat();
    let Some(size) = word(len + new.len() as u64 - whole - 8) else { return Ok(None) };
    Ok(Some(vec![Splice { at: 4, len: 4, new: size.to_vec() }, Splice { at, len: whole, new }]))
}

// ---- FLAC ------------------------------------------------------------------

fn flac(f: &mut std::fs::File, changes: &[Change]) -> Result<Option<Vec<Splice>>> {
    let (mut at, mut first_end) = (4u64, 0);
    loop {
        let h = read(f, at, 4)?;
        let (last, kind, n) = (h[0] & 0x80 != 0, h[0] & 0x7f, u64::from(be32(&h) & 0xff_ffff));
        if first_end == 0 {
            first_end = at + 4 + n;
        }
        if kind == 4 {
            let body = read(f, at + 4, n)?;
            let Some(new) = comments(&body, changes) else { return Ok(None) };
            return Ok((new.len() < 1 << 24).then(|| vec![Splice { at, len: 4 + n, new: [&[h[0]][..], &(new.len() as u32).to_be_bytes()[1..], &new].concat() }]));
        }
        if last {
            if at + 4 + n == first_end {
                // (The only block, marked as the last: the library knows what to do.)
                return Ok(None);
            }
            let empty = [&4u32.to_le_bytes()[..], b"Gamp", &0u32.to_le_bytes()].concat();
            let Some(new) = comments(&empty, changes) else { return Ok(None) };
            return Ok(Some(vec![Splice { at: first_end, len: 0, new: [&[4][..], &(new.len() as u32).to_be_bytes()[1..], &new].concat() }]));
        }
        at += 4 + n;
    }
}

fn has(c: &[u8], key: &str) -> bool {
    c.len() > key.len() && c[key.len()] == b'=' && c[..key.len()].eq_ignore_ascii_case(key.as_bytes())
}

/// Sets the first comment with one of these keys, the one shown; empty: all go.
fn set(list: &mut Vec<Vec<u8>>, keys: &[&str], v: &str) {
    let key = keys.iter().find(|k| list.iter().any(|c| has(c, k))).unwrap_or(&keys[0]);
    if v.is_empty() {
        return list.retain(|c| !keys.iter().any(|k| has(c, k)));
    }
    match list.iter_mut().find(|c| has(c, key)) {
        Some(c) => c.splice(key.len() + 1.., v.bytes()).for_each(drop),
        None => list.push(format!("{key}={v}").into_bytes()),
    }
}

/// Vorbis comments ("KEY=value") with the changes.
fn comments(b: &[u8], changes: &[Change]) -> Option<Vec<u8>> {
    let word = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize);
    let vendor = 4 + word(0)?;
    let (mut at, mut list) = (vendor + 4, Vec::<Vec<u8>>::new());
    for _ in 0..word(vendor)? {
        let n = word(at)?;
        list.push(b.get(at + 4..(at + 4).checked_add(n)?)?.to_vec());
        at += 4 + n;
    }
    let rest = b.get(at..)?;
    for (field, v) in changes {
        match *field {
            TITLE => set(&mut list, &["TITLE"], v),
            ARTIST => set(&mut list, &["ARTIST"], v),
            ALBUM => set(&mut list, &["ALBUM"], v),
            GENRE => set(&mut list, &["GENRE"], v),
            COMMENT => set(&mut list, &["COMMENT"], v),
            TRACK => {
                let (n, of) = track(v).map_or((String::new(), String::new()), |(n, of)| (n.to_string(), of.map(|n| n.to_string()).unwrap_or_default()));
                set(&mut list, &["TRACKNUMBER", "TRACKNUM"], &n);
                set(&mut list, &["TRACKTOTAL", "TOTALTRACKS"], &of);
            }
            _ => {
                let keys = ["YEAR", "DATE"];
                if v.is_empty() {
                    set(&mut list, &keys, "");
                    continue;
                }
                // Both, when both are there; the date keeps its month and day.
                let mut found = false;
                for c in &mut list {
                    if keys.iter().any(|k| has(c, k)) {
                        let old = String::from_utf8_lossy(&c[5..]).into_owned();
                        c.splice(5.., dated(&old, v).into_bytes()).for_each(drop);
                        found = true;
                    }
                }
                if !found {
                    list.push(format!("DATE={v}").into_bytes());
                }
            }
        }
    }
    let mut out = [&b[..vendor], &(list.len() as u32).to_le_bytes()].concat();
    list.iter().for_each(|c| out.extend([&(c.len() as u32).to_le_bytes()[..], c].concat()));
    out.extend_from_slice(rest);
    Some(out)
}

// ---- MP4 -------------------------------------------------------------------

/// The boxes in `b`: name, where it begins, where its contents do, and its end.
fn boxes(b: &[u8], from: usize, to: usize) -> Option<Vec<([u8; 4], usize, usize)>> {
    let (mut at, mut out) = (from, Vec::new());
    while at + 8 <= to {
        let n = be32(&b[at..]) as usize;
        // (Longer than 4 GB, or "to the end of the file": not in here.)
        if n < 8 || n > to - at {
            return None;
        }
        out.push((b[at + 4..at + 8].try_into().ok()?, at, at + n));
        at += n;
    }
    // A user data list may end in four zeros.
    b[at..to].iter().all(|x| *x == 0).then_some(out)
}

fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
}

fn data(kind: u32, body: &[u8]) -> Vec<u8> {
    atom(b"data", &[&kind.to_be_bytes()[..], &[0; 4], body].concat())
}

fn mp4(f: &mut std::fs::File, changes: &[Change]) -> Result<Option<Vec<Splice>>> {
    // The outermost boxes: where the index is, and whether the music follows it.
    let end = f.metadata()?.len();
    let (mut at, mut moov, mut after) = (0u64, None, false);
    while at + 8 <= end {
        let h = read(f, at, 16.min(end - at))?;
        let n = match be32(&h) {
            0 => end - at,
            1 if h.len() == 16 => u64::from_be_bytes(h[8..].try_into().expect("eight")),
            n => u64::from(n),
        };
        if n < 8 || n > end - at || &h[4..8] == b"moof" {
            return Ok(None);
        }
        match &h[4..8] {
            b"moov" if be32(&h) > 1 && n <= 256 << 20 => moov = Some((at, n)),
            b"mdat" => after |= moov.is_some(),
            _ => {}
        }
        at += n;
    }
    let Some((at, n)) = moov else { return Ok(None) };
    let b = read(f, at, n)?;
    Ok(index(&b, at, after, changes).map(|new| vec![Splice { at, len: n, new }]))
}

/// The index (moov) with the changes. `at`: where it is; `after`: music follows it.
fn index(b: &[u8], at: u64, after: bool, changes: &[Change]) -> Option<Vec<u8>> {
    let inside = |r: (usize, usize), kind: &[u8; 4]| boxes(b, r.0, r.1)?.into_iter().find(|x| &x.0 == kind).map(|x| (x.1, x.2));
    let udta = inside((8, b.len()), b"udta")?;
    let meta = inside((udta.0 + 8, udta.1), b"meta")?;
    // (With four bytes before its first box; QuickTime's has none.)
    let skip = if b.get(meta.0 + 12..meta.0 + 16)? == b"hdlr" { 8 } else { 12 };
    let ilst = inside((meta.0 + skip, meta.1), b"ilst")?;
    let mut list: Vec<([u8; 4], Vec<u8>)> = boxes(b, ilst.0 + 8, ilst.1)?.into_iter().map(|(k, from, to)| (k, b[from..to].to_vec())).collect();
    for (field, v) in changes {
        let kind: &[u8; 4] = match *field {
            TITLE => b"\xa9nam",
            ARTIST => b"\xa9ART",
            ALBUM => b"\xa9alb",
            YEAR => b"\xa9day",
            TRACK => b"trkn",
            GENRE => b"\xa9gen",
            _ => b"\xa9cmt",
        };
        if *field == GENRE {
            // (The old way, a number, would contradict it.)
            list.retain(|(k, _)| k != b"gnre");
        }
        let old = list.iter().position(|(k, _)| k == kind);
        let gone = v.is_empty() || *field == TRACK && track(v).is_none();
        if gone {
            list.retain(|(k, _)| k != kind);
            continue;
        }
        // The first value is the one shown; any others stay behind it.
        let values = old.and_then(|i| boxes(&list[i].1, 8, list[i].1.len())).unwrap_or_default();
        let was = |i: usize| values.first().and_then(|x| list[i].1.get(x.1 + 16..x.2)).unwrap_or_default().to_vec();
        let rest = old.and_then(|i| list[i].1.get(values.first()?.2..)).unwrap_or_default().to_vec();
        let first = match *field {
            TRACK => {
                let (n, of) = track(v).expect("looked at above");
                let mut t = old.map(was).filter(|t| t.len() >= 6).unwrap_or_else(|| vec![0; 8]);
                t[2..4].copy_from_slice(&(n.min(65535) as u16).to_be_bytes());
                t[4..6].copy_from_slice(&(of.unwrap_or(0).min(65535) as u16).to_be_bytes());
                data(0, &t)
            }
            YEAR => data(1, dated(&old.map(was).map(|t| String::from_utf8_lossy(&t).into_owned()).unwrap_or_default(), v).as_bytes()),
            _ => data(1, v.as_bytes()),
        };
        let new = (*kind, atom(kind, &[first, rest].concat()));
        match old {
            Some(i) => list[i] = new,
            None => list.push(new),
        }
    }
    let new = atom(b"ilst", &list.into_iter().flat_map(|(_, b)| b).collect::<Vec<u8>>());
    let mut out = [&b[..ilst.0], &new].concat();
    // Free room behind it takes up the difference, when it can: then nothing moves.
    let mut to = ilst.1;
    let grown = new.len() as i64 - (ilst.1 - ilst.0) as i64;
    if let Some((_, from, end)) = boxes(b, ilst.1, meta.1)?.first().filter(|x| &x.0 == b"free") {
        let room = (end - from) as i64 - grown;
        if room >= 8 {
            out.extend(atom(b"free", &vec![0; room as usize - 8]));
            to = *end;
        }
    }
    out.extend_from_slice(&b[to..]);
    let moved = out.len() as i64 - b.len() as i64;
    for from in [0, udta.0, meta.0] {
        let n = u32::try_from(i64::from(be32(&b[from..])) + moved).ok()?;
        out[from..from + 4].copy_from_slice(&n.to_be_bytes());
    }
    if after && moved != 0 {
        // The tracks say where in the file their pieces are. (They come before or
        // after the tag in here: looked for in what is written.)
        let end = out.len();
        for (_, from, to) in boxes(&out, 8, end)?.into_iter().filter(|x| &x.0 == b"trak") {
            offsets(&mut out, from + 8, to, at, moved)?;
        }
    }
    Some(out)
}

/// Moves the places in a track's stco or co64 that lie behind the index.
fn offsets(b: &mut [u8], from: usize, to: usize, index: u64, moved: i64) -> Option<()> {
    for (kind, at, end) in boxes(b, from, to)? {
        match &kind {
            b"mdia" | b"minf" | b"stbl" => offsets(b, at + 8, end, index, moved)?,
            b"stco" | b"co64" => {
                let wide = if &kind == b"co64" { 8 } else { 4 };
                let n = be32(b.get(at + 12..at + 16)?) as usize;
                for x in b.get_mut(at + 16..(at + 16).checked_add(n.checked_mul(wide)?)?)?.chunks_exact_mut(wide) {
                    let old = x.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
                    if old > index {
                        let new = old.checked_add_signed(moved)?;
                        if wide == 4 { x.copy_from_slice(&u32::try_from(new).ok()?.to_be_bytes()) } else { x.copy_from_slice(&new.to_be_bytes()) }
                    }
                }
            }
            _ => {}
        }
    }
    Some(())
}
