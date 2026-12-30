//! CUE sheets: one big audio file (or a few) split into tracks.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct CueTrack {
    /// Absolute, resolved next to the .cue.
    pub file: PathBuf,
    pub number: u32,
    pub title: String,
    pub performer: String,
    /// Seconds into `file`, from INDEX 01.
    pub start: f64,
    /// The next track's start in the same file; None plays to the end.
    pub end: Option<f64>,
}

/// Formats a sheet's FILE may really be in, when the named one isn't there.
const AUDIO_EXTS: &[&str] = &["flac", "ape", "wv", "wav", "mp3", "m4a", "ogg", "opus"];

pub fn read(cue_path: &Path) -> anyhow::Result<Vec<CueTrack>> {
    let bytes = std::fs::read(cue_path)?;
    Ok(parse(cue_path, &decode(&bytes)))
}

/// UTF-8 or UTF-16 by its mark, UTF-8 without one, else Windows-1252, which is what most older rippers wrote.
fn decode(bytes: &[u8]) -> String {
    if let Some((marked, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return marked.decode(bytes).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| cp1252(b)).collect(),
    }
}

fn cp1252(b: u8) -> char {
    const HIGH: [u16; 32] = [
        0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D, 0x017D, 0x8F,
        0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
    ];
    match b {
        0x80..=0x9F => char::from_u32(HIGH[(b - 0x80) as usize] as u32).unwrap_or('\u{FFFD}'),
        _ => b as char,
    }
}

struct Pending {
    number: u32,
    title: String,
    performer: Option<String>,
    file: Option<PathBuf>,
    start: Option<f64>,
}

pub fn parse(cue_path: &Path, text: &str) -> Vec<CueTrack> {
    let dir = cue_path.parent().unwrap_or(Path::new("."));
    let mut album_performer = String::new();
    let mut file: Option<PathBuf> = None;
    let mut current: Option<Pending> = None;
    let mut done = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        let (cmd, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match cmd.to_ascii_uppercase().as_str() {
            "FILE" => file = Some(resolve(dir, &file_name(rest))),
            "TRACK" => {
                done.extend(current.take());
                let number = rest.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0);
                current = Some(Pending { number, title: String::new(), performer: None, file: None, start: None });
            }
            "TITLE" => {
                if let Some(t) = current.as_mut() {
                    t.title = unquote(rest);
                }
            }
            "PERFORMER" => match current.as_mut() {
                Some(t) => t.performer = Some(unquote(rest)),
                None => album_performer = unquote(rest),
            },
            "INDEX" => {
                let mut parts = rest.split_whitespace();
                let (Some(n), Some(at), Some(t)) = (parts.next(), parts.next(), current.as_mut()) else { continue };
                // INDEX 00 is the pregap; the track itself starts at 01.
                // The file is the one in force here: some sheets put a
                // track's pregap at the end of the previous FILE.
                if let (Ok(1), Some(s)) = (n.parse::<u32>(), timestamp(at)) {
                    t.start = Some(s);
                    t.file = file.clone();
                }
            }
            _ => {} // REM, CATALOG, FLAGS, ISRC, SONGWRITER...
        }
    }
    done.extend(current.take());

    let mut tracks: Vec<CueTrack> = done
        .into_iter()
        .filter_map(|p| {
            Some(CueTrack {
                file: p.file?,
                number: p.number,
                title: p.title,
                performer: p.performer.filter(|s| !s.is_empty()).unwrap_or_else(|| album_performer.clone()),
                start: p.start?,
                end: None,
            })
        })
        .collect();
    for i in 1..tracks.len() {
        if tracks[i].file == tracks[i - 1].file && tracks[i].start > tracks[i - 1].start {
            tracks[i - 1].end = Some(tracks[i].start);
        }
    }
    tracks
}

/// `"Some name"` or a bare word: quoted values may hold spaces, bare ones
/// are taken whole (unquoted TITLEs with spaces are common).
fn unquote(s: &str) -> String {
    match s.strip_prefix('"') {
        Some(inner) => inner.split('"').next().unwrap_or("").to_string(),
        None => s.to_string(),
    }
}

/// FILE's value without the trailing type (WAVE, MP3, BINARY...).
fn file_name(rest: &str) -> String {
    if rest.starts_with('"') {
        return unquote(rest);
    }
    match rest.rsplit_once(char::is_whitespace) {
        Some((name, _kind)) => name.trim().to_string(),
        None => rest.to_string(),
    }
}

/// mm:ss:ff, 75 frames a second. Minutes may go past 99.
fn timestamp(s: &str) -> Option<f64> {
    let mut parts = s.split(':').map(|p| p.trim().parse::<u32>().ok());
    let (m, sec, f) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() {
        return None;
    }
    Some(m as f64 * 60.0 + sec as f64 + f as f64 / 75.0)
}

/// The FILE as named, else the same name in another case, else the same
/// stem with another audio extension (rips often get re-encoded to FLAC
/// without the sheet being touched).
fn resolve(dir: &Path, name: &str) -> PathBuf {
    let name = name.replace('\\', "/");
    let named = dir.join(&name);
    if named.is_file() {
        return named;
    }
    let base = named.parent().unwrap_or(dir).to_path_buf();
    let Some(want) = named.file_name().map(|n| n.to_string_lossy().to_lowercase()) else { return named };
    let stem = Path::new(&want).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let Ok(entries) = std::fs::read_dir(&base) else { return named };
    let mut by_ext: Option<(usize, PathBuf)> = None;
    for e in entries.flatten() {
        let path = e.path();
        if !path.is_file() {
            continue;
        }
        let have = e.file_name().to_string_lossy().to_lowercase();
        if have == want {
            return path;
        }
        let have = Path::new(&have);
        let same_stem = have.file_stem().is_some_and(|s| s.to_string_lossy() == stem);
        let rank = have.extension().and_then(|x| AUDIO_EXTS.iter().position(|a| *a == x.to_string_lossy()));
        if let (true, Some(rank)) = (same_stem, rank)
            && by_ext.as_ref().is_none_or(|(r, _)| rank < *r)
        {
            by_ext = Some((rank, path));
        }
    }
    by_ext.map(|(_, p)| p).unwrap_or(named)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gamp-cue-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn typical_sheet() {
        let d = dir("typical");
        std::fs::write(d.join("Album.flac"), b"x").unwrap();
        let cue = "REM GENRE Rock\r\nREM DATE 1999\r\nPERFORMER \"The Band\"\r\nTITLE \"The Album\"\r\nFILE \"Album.flac\" WAVE\r\n  TRACK 01 AUDIO\r\n    TITLE \"One\"\r\n    PERFORMER \"Guest\"\r\n    INDEX 01 00:00:00\r\n  TRACK 02 AUDIO\r\n    TITLE Two Words\r\n    INDEX 00 03:58:00\r\n    INDEX 01 04:00:37\r\n  TRACK 03 AUDIO\r\n    TITLE \"Three\"\r\n    INDEX 01 120:01:74\r\n";
        let t = parse(&d.join("Album.cue"), cue);
        assert_eq!(t.len(), 3);
        assert_eq!(t[0].file, d.join("Album.flac"));
        assert_eq!((t[0].number, t[0].title.as_str(), t[0].performer.as_str()), (1, "One", "Guest"));
        assert_eq!((t[1].title.as_str(), t[1].performer.as_str()), ("Two Words", "The Band"));
        assert_eq!(t[0].start, 0.0);
        assert!((t[1].start - (240.0 + 37.0 / 75.0)).abs() < 1e-9, "INDEX 01, not the 00 pregap");
        assert_eq!(t[0].end, Some(t[1].start));
        assert_eq!(t[1].end, Some(t[2].start));
        assert!((t[2].start - (7201.0 + 74.0 / 75.0)).abs() < 1e-9);
        assert_eq!(t[2].end, None);
    }

    #[test]
    fn two_files() {
        let d = dir("two");
        let cue = "PERFORMER Someone\nFILE \"cd1.wav\" WAVE\nTRACK 1 AUDIO\nTITLE A\nINDEX 01 00:00:00\nTRACK 2 AUDIO\nTITLE B\nINDEX 01 01:00:00\nTRACK 3 AUDIO\nTITLE C\nINDEX 00 02:00:00\nFILE cd2.wav WAVE\nINDEX 01 00:00:00\nTRACK 4 AUDIO\nINDEX 01 00:30:00\n";
        let t = parse(&d.join("x.cue"), cue);
        assert_eq!(t.len(), 4);
        assert_eq!(t[1].file, d.join("cd1.wav"));
        assert_eq!(t[1].end, None, "last track of the first file runs to its end");
        assert_eq!(t[2].file, d.join("cd2.wav"), "INDEX 01 decides the file");
        assert_eq!(t[2].end, Some(30.0));
        assert_eq!(t[3].performer, "Someone");
        assert_eq!(t[3].title, "");
    }

    #[test]
    fn latin1_and_bom() {
        let d = dir("latin1");
        let mut bytes = b"PERFORMER \"Bj\xF6rk\"\nFILE \"a.wav\" WAVE\nTRACK 01 AUDIO\nTITLE \"Caf\xE9 \x93Noir\x94\"\nINDEX 01 00:00:00\n".to_vec();
        std::fs::write(d.join("l.cue"), &bytes).unwrap();
        let t = read(&d.join("l.cue")).unwrap();
        assert_eq!(t[0].performer, "Björk");
        assert_eq!(t[0].title, "Café \u{201C}Noir\u{201D}");

        bytes = "\u{FEFF}PERFORMER \"Björk\"\nFILE a.wav WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\n".as_bytes().to_vec();
        std::fs::write(d.join("u.cue"), &bytes).unwrap();
        let t = read(&d.join("u.cue")).unwrap();
        assert_eq!(t[0].performer, "Björk");
        assert_eq!(t[0].file, d.join("a.wav"));
    }

    #[test]
    fn file_fallbacks() {
        let d = dir("fallback");
        std::fs::write(d.join("album.flac"), b"x").unwrap();
        std::fs::write(d.join("album.mp3"), b"x").unwrap();
        std::fs::write(d.join("Other.APE"), b"x").unwrap();
        let cue = "FILE \"album.wav\" WAVE\nTRACK 01 AUDIO\nINDEX 01 00:00:00\nFILE \"OTHER.ape\" WAVE\nTRACK 02 AUDIO\nINDEX 01 00:00:00\nFILE \"gone.wav\" WAVE\nTRACK 03 AUDIO\nINDEX 01 00:00:00\n";
        let t = parse(&d.join("album.cue"), cue);
        assert_eq!(t[0].file, d.join("album.flac"), "flac beats mp3");
        // macOS and Windows find it as named; elsewhere the folder scan does.
        assert!(t[1].file.is_file() && t[1].file.to_string_lossy().to_lowercase().ends_with("other.ape"), "case-insensitive match");
        assert_eq!(t[2].file, d.join("gone.wav"), "missing stays as named");
    }

    #[test]
    fn junk_never_panics() {
        for s in ["", "TRACK", "INDEX 01", "TRACK 01 AUDIO\nINDEX 01 aa:bb:cc", "FILE\nTRACK x\nINDEX 01 1:2", "TITLE \"unterminated", "FILE \"\" WAVE\nTRACK 01\nINDEX 01 00:00:00:00"] {
            let _ = parse(Path::new("/nowhere/x.cue"), s);
        }
        assert!(parse(Path::new("/nowhere/x.cue"), "TRACK 01 AUDIO\nINDEX 01 00:00:00").is_empty(), "no FILE, no track");
    }
}
