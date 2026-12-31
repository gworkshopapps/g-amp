//! The play queue: entries, the current one, shuffle and repeat.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct Entry {
    /// A file; empty for network tracks.
    pub path: PathBuf,
    /// A network track: its address on the local server (/media/...).
    pub url: Option<String>,
    /// Endless (radio).
    pub live: bool,
    pub artist: String,
    pub title: String,
    pub duration: Option<f64>,
    /// Part of a file (a CUE track, a chapter): from `start` seconds to
    /// `end` (none: the file's end). `duration` is the part's length.
    pub start: f64,
    pub end: Option<f64>,
    /// Spoken word (an audiobook, a podcast): plays at the spoken speed,
    /// never crossfades, and keeps its place.
    pub spoken: bool,
}

impl Entry {
    /// Reads the tags, falling back to the file name.
    pub fn read(path: &Path) -> Entry {
        use lofty::prelude::*;
        let mut e = Entry { path: path.to_path_buf(), ..Default::default() };
        if let Ok(file) = gamp_core::library::read_tags(path) {
            let d = file.properties().duration().as_secs_f64();
            if d > 0.0 {
                e.duration = Some(d);
            }
            if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
                e.title = tag.title().map(|t| t.trim().to_owned()).unwrap_or_default();
                e.artist = tag.artist().map(|t| t.trim().to_owned()).unwrap_or_default();
            }
        }
        if e.title.is_empty() {
            e.title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        e
    }

    /// A track from the library's sources.
    pub fn remote(url: String, title: String, artist: String, duration: Option<f64>, live: bool) -> Entry {
        // (As a title, an address goes to Discord, scrobbles and saved lists: its password mustn't.)
        Entry { url: Some(url), title: named(title), artist: named(artist), duration, live, ..Default::default() }
    }

    /// The same track (for keeping a place in the queue).
    pub fn key(&self) -> String {
        let file = self.file_key();
        if self.start > 0.0 || self.end.is_some() { format!("{file}#{:.2}", self.start) } else { file }
    }

    /// The file or stream itself, whichever part of it this is.
    pub fn file_key(&self) -> String {
        self.url.clone().unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }

    /// The next part of the same file, straight after this one.
    pub fn runs_into(&self, next: &Entry) -> bool {
        self.end.is_some_and(|end| (next.start - end).abs() < 0.01) && next.path == self.path && next.url == self.url
    }

    /// "Artist - Title", or just the title.
    pub fn display(&self) -> String {
        if self.artist.is_empty() { self.title.clone() } else { format!("{} - {}", self.artist, self.title) }
    }
}

pub const AUDIO: &[&str] = &["mp3", "flac", "m4a", "m4b", "mp4", "aac", "ogg", "oga", "wav", "aif", "aiff", "alac", "mka", "webm", "caf", "opus", "wv"];

pub fn is_audio(p: &Path) -> bool {
    p.extension().map(|e| AUDIO.contains(&e.to_string_lossy().to_lowercase().as_str())).unwrap_or(false)
}

fn is_cue(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cue"))
}

/// Files, and every audio file inside folders, in name order. A folder's
/// CUE sheet stands for the files it splits into tracks.
pub fn expand(paths: &[PathBuf]) -> Vec<PathBuf> {
    expand_in(paths, &mut Vec::new())
}

/// `above`: the folders being read, so a link back to one of them isn't followed round and round.
fn expand_in(paths: &[PathBuf], above: &mut Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            let real = p.canonicalize().unwrap_or_else(|_| p.clone());
            if above.contains(&real) {
                continue;
            }
            above.push(real);
            let mut inner: Vec<PathBuf> = std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
            inner.sort_by_key(|p| p.to_string_lossy().to_lowercase());
            inner.retain(|p| !p.file_name().is_some_and(|n| gamp_core::library::hidden(&n.to_string_lossy())));
            let split: std::collections::HashSet<PathBuf> = inner.iter().filter(|p| is_cue(p)).flat_map(|c| gamp_core::cue::read(c).unwrap_or_default()).map(|t| t.file).collect();
            inner.retain(|p| !split.contains(p));
            out.extend(expand_in(&inner, above));
            above.pop();
        } else if is_audio(p) || is_cue(p) {
            out.push(p.clone());
        }
    }
    out
}

/// A line of a saved .m3u/.m3u8/.pls playlist.
#[derive(Clone, Debug, PartialEq)]
pub enum Listed {
    /// A file on disk.
    File(PathBuf),
    /// A stream or web address, with what the playlist says about it.
    Link { url: String, title: String, duration: Option<f64> },
    /// Part of a file (Gamp's own `#EXTGAMP-PART:start,end` line before it).
    Part { path: PathBuf, start: f64, end: Option<f64>, title: String },
}

/// A web address as a name for what is behind it: the file's, or the host's.
/// Never what else can be in one (a password, a key). Other names stay.
pub fn named(title: String) -> String {
    let Some(u) = title.contains("://").then(|| reqwest::Url::parse(title.trim()).ok()).flatten().filter(|u| u.has_host()) else { return title };
    let file = u.path().rsplit('/').next().map(unpercent).filter(|f| is_audio(Path::new(f)));
    match file {
        Some(f) => Path::new(&f).file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        None => u.host_str().unwrap_or_default().to_owned(),
    }
}

/// The playlist files Gamp opens.
pub const LISTS: &[&str] = &["m3u", "m3u8", "pls", "wpl", "asx", "xspf", "b4s"];

pub fn is_list(p: &Path) -> bool {
    p.extension().is_some_and(|e| LISTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// What a playlist lists: files (relative paths are relative to the
/// playlist) and addresses, with the titles and lengths it gives them.
pub fn read_list(path: &Path) -> Vec<Listed> {
    let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
    let text = decode(&bytes);
    let base = path.parent().unwrap_or(Path::new("."));
    let start = text.trim_start();
    if start.starts_with('<') {
        parse_xml(&text, base)
    } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pls")) || start.to_ascii_lowercase().starts_with("[playlist]") {
        parse_pls(&text, base)
    } else {
        parse_m3u(&text, base)
    }
}

/// A playlist's text however it was saved: UTF-8 or UTF-16 (by its mark),
/// else the one-byte Windows text old players wrote.
fn decode(bytes: &[u8]) -> String {
    let (text, _, bad) = encoding_rs::UTF_8.decode(bytes);
    if bad { encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned() } else { text.into_owned() }
}

/// Seconds as a playlist writes them; not "inf", "NaN" or more than a year.
fn secs(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|d| (0.0..3.2e7).contains(d))
}

fn listed(place: &str, base: &Path, title: String, duration: Option<f64>) -> Option<Listed> {
    if let Some(file) = place.strip_prefix("file:") {
        // file:///folder/a%20b.mp3, file://localhost/C:/…, and Winamp 3's file:C:\…
        let file = unpercent(file.trim_start_matches("//localhost").trim_start_matches("//"));
        let file = if file.as_bytes().get(2) == Some(&b':') { file.trim_start_matches('/') } else { &file };
        // Not `listed` again: "file:file:file:…" has no end.
        let p = find(file, base);
        return is_audio(&p).then_some(Listed::File(p));
    }
    if place.contains("://") {
        let title = if title.is_empty() { place.to_owned() } else { title };
        return Some(Listed::Link { url: place.to_owned(), title, duration });
    }
    let p = find(place, base);
    is_audio(&p).then_some(Listed::File(p))
}

/// Where a listed file is. A playlist made on Windows or on another disk
/// names folders that are not here, so when the path as written is missing,
/// its last parts are tried beside the playlist and up to two folders above.
fn find(place: &str, base: &Path) -> PathBuf {
    let p = PathBuf::from(place);
    let p = if p.is_absolute() { p } else { base.join(p) };
    // (No system knows a path as long as that.)
    if p.exists() || place.len() > 4096 {
        return p;
    }
    let parts: Vec<&str> = place.split(['\\', '/']).filter(|s| !s.is_empty() && !s.ends_with(':')).collect();
    let under = |dir: &Path, from: usize| parts[from..].iter().fold(dir.to_path_buf(), |d, s| d.join(s));
    let found = base.ancestors().take(3).flat_map(|dir| (parts.len().saturating_sub(16)..parts.len()).map(move |i| (dir, i))).map(|(dir, i)| under(dir, i)).find(|c| c.exists());
    // Not found: on a Mac, "Band\Song.mp3" is still shown as Song, not as one odd file name.
    found.unwrap_or(if place.contains('\\') && !cfg!(windows) { under(base, 0) } else { p })
}

fn unpercent(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = if b[i] == b'%' { s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) } else { None };
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// XML's `&amp;`, `&#39;` and `&#x27;` as the letters they stand for.
fn unescape(s: &str) -> String {
    let mut parts = s.split('&');
    let mut out = parts.next().unwrap_or("").to_owned();
    for p in parts {
        let letter = p.split_once(';').and_then(|(name, rest)| {
            let c = match name {
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "amp" => '&',
                _ => {
                    let n = name.strip_prefix('#')?;
                    let code = n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok());
                    char::from_u32(code?)?
                }
            };
            Some((c, rest))
        });
        match letter {
            Some((c, rest)) => {
                out.push(c);
                out.push_str(rest);
            }
            None => {
                out.push('&');
                out.push_str(p);
            }
        }
    }
    out
}

/// What the XML playlists list (.wpl, .asx, .xspf, .b4s). Each names its
/// tracks in one attribute or element, so no XML reader is needed.
fn parse_xml(text: &str, base: &Path) -> Vec<Listed> {
    let low = text.to_ascii_lowercase(); // same byte positions as `text`
    let mut out = Vec::new();
    for (open, close) in [("<media src=\"", "\""), ("<ref href=\"", "\""), ("<location>", "</location>"), ("playstring=\"", "\"")] {
        let mut at = 0;
        while let Some(i) = low[at..].find(open) {
            let start = at + i + open.len();
            let Some(len) = low[start..].find(close) else { break };
            let place = unescape(text[start..start + len].trim());
            out.extend(listed(&place, base, String::new(), None));
            at = start + len;
        }
    }
    out
}

fn parse_m3u(text: &str, base: &Path) -> Vec<Listed> {
    let mut out = Vec::new();
    let mut title = String::new();
    let mut duration = None;
    let mut part: Option<(f64, Option<f64>)> = None;
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(info) = l.strip_prefix("#EXTINF:") {
            let (secs, name) = info.split_once(',').unwrap_or((info, ""));
            duration = self::secs(secs).filter(|d| *d > 0.0);
            title = name.trim().to_owned();
        } else if let Some(range) = l.strip_prefix("#EXTGAMP-PART:") {
            let (a, b) = range.split_once(',').unwrap_or((range, ""));
            part = secs(a).map(|a| (a, secs(b)));
        } else if !l.starts_with('#') {
            let title = std::mem::take(&mut title);
            let item = listed(l, base, title.clone(), duration.take());
            out.extend(match (item, part.take()) {
                (Some(Listed::File(path)), Some((start, end))) => Some(Listed::Part { path, start, end, title }),
                (item, _) => item,
            });
        }
    }
    out
}

fn parse_pls(text: &str, base: &Path) -> Vec<Listed> {
    // File1=, Title1=, Length1= in any order.
    let mut rows: std::collections::BTreeMap<usize, (String, String, Option<f64>)> = Default::default();
    for l in text.lines().map(str::trim) {
        let Some((k, v)) = l.split_once('=') else { continue };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        let field = |name: &str| k.strip_prefix(name).and_then(|n| n.parse::<usize>().ok());
        if let Some(n) = field("file") {
            rows.entry(n).or_default().0 = v.to_owned();
        } else if let Some(n) = field("title") {
            rows.entry(n).or_default().1 = v.to_owned();
        } else if let Some(n) = field("length") {
            rows.entry(n).or_default().2 = secs(v).filter(|d| *d > 0.0);
        }
    }
    rows.into_values().filter(|(f, _, _)| !f.is_empty()).filter_map(|(f, t, d)| listed(&f, base, t, d)).collect()
}

/// MISC › Sort list, as Winamp offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    Title,
    Filename,
    Path,
    Reverse,
    Random,
}

impl Sort {
    pub const ALL: [Sort; 5] = [Sort::Title, Sort::Filename, Sort::Path, Sort::Reverse, Sort::Random];

    pub fn id(self) -> &'static str {
        match self {
            Sort::Title => "sort:title",
            Sort::Filename => "sort:filename",
            Sort::Path => "sort:path",
            Sort::Reverse => "sort:reverse",
            Sort::Random => "sort:random",
        }
    }

    pub fn from_id(id: &str) -> Option<Sort> {
        Sort::ALL.into_iter().find(|s| s.id() == id)
    }

    pub fn label(self) -> &'static str {
        match self {
            Sort::Title => "Sort list by title",
            Sort::Filename => "Sort list by filename",
            Sort::Path => "Sort list by path and filename",
            Sort::Reverse => "Reverse list",
            Sort::Random => "Randomize list",
        }
    }
}

fn xorshift(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

fn seed_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) | 1
}

#[derive(Default)]
pub struct Playlist {
    pub entries: Vec<Entry>,
    pub current: usize,
    pub shuffle: bool,
    pub repeat: bool,
    /// The order to play in when shuffling.
    order: Vec<usize>,
}

impl Playlist {
    pub fn set(&mut self, entries: Vec<Entry>) {
        self.entries = entries;
        self.current = 0;
        self.reshuffle();
    }

    pub fn append(&mut self, entries: Vec<Entry>) {
        let had = self.entries.len();
        self.entries.extend(entries);
        if !self.shuffle || had == 0 {
            return self.reshuffle();
        }
        // Among those still to come; what was heard stays behind.
        let mut seed = seed_now();
        for i in had..self.entries.len() {
            let from = self.pos() + 1;
            let at = from + (xorshift(&mut seed) % (self.order.len() - from + 1) as u64) as usize;
            self.order.insert(at, i);
        }
    }

    pub fn current(&self) -> Option<&Entry> {
        self.entries.get(self.current)
    }

    pub fn reshuffle(&mut self) {
        let n = self.entries.len();
        self.order = (0..n).collect();
        if self.shuffle && n > 1 {
            // A small xorshift is plenty for shuffling a playlist.
            let mut seed = seed_now();
            for i in (1..n).rev() {
                self.order.swap(i, (xorshift(&mut seed) % (i as u64 + 1)) as usize);
            }
            // The playing track comes first, so every other one is still to come.
            let at = self.pos();
            self.order.swap(0, at);
        }
    }

    /// Only these rows stay; shuffling, what was heard stays behind. The current one
    /// may go: then it's the one that came after it. False when there was none.
    pub fn keep(&mut self, keep: &std::collections::BTreeSet<usize>) -> bool {
        let old: Vec<usize> = if self.shuffle && self.order.len() == self.entries.len() { std::mem::take(&mut self.order) } else { (0..self.entries.len()).collect() };
        let mut new = vec![None; self.entries.len()];
        for (n, i) in keep.range(..new.len()).enumerate() {
            new[*i] = Some(n);
        }
        let at = old.iter().position(|i| *i == self.current).unwrap_or(0);
        let next = old.iter().skip(at).find_map(|i| new.get(*i).copied().flatten());
        self.order = old.iter().filter_map(|i| new.get(*i).copied().flatten()).collect();
        let mut i = 0;
        self.entries.retain(|_| {
            i += 1;
            new[i - 1].is_some()
        });
        self.current = next.or(self.order.first().copied()).unwrap_or(0);
        next.is_some()
    }

    /// Goes to entry `i`, picked by hand. Shuffling, the ones not played yet
    /// still follow it.
    pub fn pick(&mut self, i: usize) {
        let at = self.pos();
        let first = at == 0;
        if self.shuffle && !first && i != self.current {
            self.order.retain(|x| *x != i);
            let at = self.pos();
            self.order.insert(at + 1, i);
        }
        self.current = i;
        if self.shuffle && first {
            self.reshuffle();
        }
    }

    /// Reorders the list; the playing track keeps playing (its index moves).
    pub fn sort(&mut self, how: Sort) {
        let name = |e: &Entry| match &e.url {
            Some(_) => e.display(),
            None => e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        };
        // (With their old rows: the same song can be there twice.)
        let mut rows: Vec<(usize, Entry)> = std::mem::take(&mut self.entries).into_iter().enumerate().collect();
        match how {
            Sort::Title => rows.sort_by_cached_key(|(_, e)| e.display().to_lowercase()),
            Sort::Filename => rows.sort_by_cached_key(|(_, e)| name(e).to_lowercase()),
            Sort::Path => rows.sort_by_cached_key(|(_, e)| e.key().to_lowercase()),
            Sort::Reverse => rows.reverse(),
            Sort::Random => {
                let mut seed = seed_now();
                for i in (1..rows.len()).rev() {
                    rows.swap(i, (xorshift(&mut seed) % (i as u64 + 1)) as usize);
                }
            }
        }
        self.current = rows.iter().position(|(was, _)| *was == self.current).unwrap_or(0);
        self.entries = rows.into_iter().map(|(_, e)| e).collect();
        self.reshuffle();
    }

    fn pos(&self) -> usize {
        self.order.iter().position(|i| *i == self.current).unwrap_or(0)
    }

    /// The entry after `current`, wrapping only with repeat.
    pub fn after(&self, index: usize) -> Option<usize> {
        let n = self.entries.len();
        if n == 0 {
            return None;
        }
        let pos = self.order.iter().position(|i| *i == index).unwrap_or(0);
        if pos + 1 < n {
            Some(self.order[pos + 1])
        } else if self.repeat {
            Some(self.order[0])
        } else {
            None
        }
    }

    pub fn next(&mut self) -> bool {
        match self.after(self.current) {
            Some(i) => {
                self.current = i;
                true
            }
            None => false,
        }
    }

    pub fn previous(&mut self) -> bool {
        let n = self.entries.len();
        if n == 0 {
            return false;
        }
        let pos = self.pos();
        self.current = if pos > 0 { self.order[pos - 1] } else if self.repeat { self.order[n - 1] } else { return false };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(path: &str, title: &str) -> Entry {
        Entry { path: PathBuf::from(path), title: title.into(), ..Default::default() }
    }

    #[test]
    fn sorts_keep_the_playing_track() {
        let mut p = Playlist::default();
        p.set(vec![song("/b/02 Zed.mp3", "Zed"), song("/a/09 Alpha.mp3", "Alpha"), Entry::remote("/media/x".into(), "Mid".into(), "Band".into(), None, false)]);
        p.current = 2;
        p.sort(Sort::Title);
        assert_eq!(p.entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Alpha", "Mid", "Zed"]);
        assert_eq!(p.current, 1, "Band - Mid still plays");
        p.sort(Sort::Filename);
        assert_eq!(p.entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Zed", "Alpha", "Mid"], "02 < 09 < Band");
        p.sort(Sort::Path);
        assert_eq!(p.entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Alpha", "Zed", "Mid"], "/a < /b < /media");
        p.sort(Sort::Reverse);
        assert_eq!(p.entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Mid", "Zed", "Alpha"]);
        assert_eq!(p.current, 0);
        p.sort(Sort::Random);
        assert_eq!(p.entries.len(), 3);
        assert_eq!(p.entries[p.current].title, "Mid");
        assert_eq!(Sort::from_id("sort:random"), Some(Sort::Random));
    }

    #[test]
    fn lists_files_and_links() {
        let dir = std::env::temp_dir().join(format!("gamp-lists-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.mp3"), b"").unwrap();
        let m3u = dir.join("mix.m3u8");
        std::fs::write(
            &m3u,
            "#EXTM3U\n#EXTINF:12,Local Song\na.mp3\n#EXTINF:-1,SomaFM\nhttp://ice.somafm.com/groovesalad\n#EXTINF:200,Art - Title\nhttp://127.0.0.1:8742/media/local/7?s=x\nnotes.txt\n",
        )
        .unwrap();
        let got = read_list(&m3u);
        assert_eq!(got.len(), 3, "{got:?}");
        assert_eq!(got[0], Listed::File(dir.join("a.mp3")));
        assert_eq!(got[1], Listed::Link { url: "http://ice.somafm.com/groovesalad".into(), title: "SomaFM".into(), duration: None });
        assert_eq!(got[2], Listed::Link { url: "http://127.0.0.1:8742/media/local/7?s=x".into(), title: "Art - Title".into(), duration: Some(200.0) });

        let pls = dir.join("mix.pls");
        std::fs::write(&pls, "[playlist]\nNumberOfEntries=2\nFile1=a.mp3\nTitle1=Song\nLength1=12\nFile2=https://x.example/live\nTitle2=Live One\nLength2=-1\n").unwrap();
        let got = read_list(&pls);
        assert_eq!(got, vec![Listed::File(dir.join("a.mp3")), Listed::Link { url: "https://x.example/live".into(), title: "Live One".into(), duration: None }]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn made_up_times_and_nested_addresses_do_no_harm() {
        let base = Path::new("/m");
        for bad in ["inf", "NaN", "1e300", "-5"] {
            let got = parse_m3u(&format!("#EXTINF:{bad},T\nhttp://x.example/a.mp3\n#EXTGAMP-PART:{bad},{bad}\nb.mp3\n"), base);
            assert_eq!(got[0], Listed::Link { url: "http://x.example/a.mp3".into(), title: "T".into(), duration: None }, "{bad}");
            assert_eq!(got[1], Listed::File("/m/b.mp3".into()), "{bad}");
        }
        let got = parse_pls("File1=http://x.example/a.mp3\nLength1=1e300\n", base);
        assert!(matches!(&got[0], Listed::Link { duration: None, .. }));
        parse_m3u(&"file:".repeat(100_000), base);
    }

    #[cfg(unix)]
    #[test]
    fn folders_linked_into_themselves_are_read_once() {
        let dir = std::env::temp_dir().join(format!("gamp-loop-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("in")).unwrap();
        std::fs::write(dir.join("in/a.mp3"), b"").unwrap();
        std::os::unix::fs::symlink(&dir, dir.join("in/up")).unwrap();
        assert_eq!(expand(std::slice::from_ref(&dir)), [dir.join("in/a.mp3")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_playlists_open() {
        let dir = std::env::temp_dir().join(format!("gamp-old-lists-{}", std::process::id()));
        let lists = dir.join("Music").join("Lists");
        std::fs::create_dir_all(&lists).unwrap();
        std::fs::create_dir_all(dir.join("Music").join("Band")).unwrap();
        let song = dir.join("Music").join("Band").join("Café & Bar.mp3");
        std::fs::write(&song, b"").unwrap();
        let song = song.canonicalize().unwrap();
        let files = |name: &str, bytes: &[u8]| {
            let p = lists.join(name);
            std::fs::write(&p, bytes).unwrap();
            read_list(&p).into_iter().map(|l| match l { Listed::File(f) => f.canonicalize().unwrap_or(f), l => panic!("{l:?}") }).collect::<Vec<_>>()
        };
        // Windows text (é is one byte) and a path from a disk that is not here.
        assert_eq!(files("win.m3u", b"#EXTM3U\r\n#EXTINF:5,x\r\nD:\\Music\\Band\\Caf\xe9 & Bar.mp3\r\n"), [song.clone()]);
        // UTF-8 with a mark and no header, relative with backslashes.
        assert_eq!(files("mark.m3u8", "\u{feff}..\\Band\\Café & Bar.mp3\n".as_bytes()), [song.clone()]);
        // UTF-16, as Windows Media Player saved them.
        let wpl: Vec<u8> = [0xFF, 0xFE].into_iter().chain("<?wpl version=\"1.0\"?><smil><body><seq><media src=\"..\\Band\\Café &amp; Bar.mp3\"/></seq></body></smil>".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(files("wmp.wpl", &wpl), [song.clone()]);
        assert_eq!(files("x.xspf", "<playlist><trackList><track><location>file:///C:/Music/Band/Caf%C3%A9%20&amp;%20Bar.mp3</location></track></trackList></playlist>".as_bytes()), [song.clone()]);
        assert_eq!(files("w3.b4s", "<WinampXML><playlist><entry Playstring=\"file:C:\\Music\\Band\\Café &amp; Bar.mp3\"><Name>x</Name></entry></playlist></WinampXML>".as_bytes()), [song.clone()]);
        let asx = lists.join("radio.asx");
        std::fs::write(&asx, "<ASX version=\"3.0\"><Entry><Ref href=\"http://a.example/live\"/></Entry></ASX>").unwrap();
        assert_eq!(read_list(&asx), [Listed::Link { url: "http://a.example/live".into(), title: "http://a.example/live".into(), duration: None }]);
        // A file that is nowhere is still listed, by its own name.
        let gone = files("gone.m3u", b"C:\\Old\\Lost.mp3\n");
        assert_eq!(gone[0].file_name().unwrap(), "Lost.mp3");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Winamp's "Generate HTML playlist": a dark page listing the tracks.
pub fn html(entries: &[Entry]) -> String {
    fn esc(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    }
    let total: f64 = entries.iter().filter_map(|e| e.duration).sum();
    let timed = entries.iter().filter(|e| e.duration.is_some()).count();
    let average = if timed > 0 { total / timed as f64 } else { 0.0 };
    let mut out = String::from(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>Gamp Generated PlayList</title>\n\
         <style>\nbody { background: #000080; color: #ffffff; font-family: Arial, Helvetica, sans-serif; margin: 0; padding: 20px; }\n\
         h1 { font-family: 'Arial Black', Arial, sans-serif; font-size: 40px; margin: 0; text-align: center; letter-spacing: 2px; }\n\
         h2 { font-size: 20px; font-weight: normal; margin: 0 0 20px; text-align: center; }\n\
         hr { border: 0; border-top: 1px solid #ffffff; }\n\
         p { font-size: 13px; }\n\
         ol { font-size: 14px; line-height: 1.6; }\n\
         .time { color: #a0a0ff; }\n\
         </style>\n</head>\n<body>\n<h1>GAMP</h1>\n<h2>playlist</h2>\n<hr>\n",
    );
    out.push_str(&format!(
        "<p>{} track{} in playlist, average track length: {}<br>\nPlaylist length: {}<br>\nRight-click here to save this HTML file.</p>\n<hr>\n<ol>\n",
        entries.len(),
        if entries.len() == 1 { "" } else { "s" },
        clock_text(average),
        length_text(total),
    ));
    for e in entries {
        let name = if e.title.is_empty() { e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { e.display() };
        match e.duration {
            Some(d) => out.push_str(&format!("<li>{} <span class=\"time\">({})</span></li>\n", esc(&name), clock_text(d))),
            None => out.push_str(&format!("<li>{}</li>\n", esc(&name))),
        }
    }
    out.push_str("</ol>\n</body>\n</html>\n");
    out
}

fn clock_text(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn length_text(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    let (h, m, sec) = (s / 3600, s / 60 % 60, s % 60);
    let mut parts = Vec::new();
    if h > 0 {
        parts.push(format!("{h} hour{}", if h == 1 { "" } else { "s" }));
    }
    if m > 0 || h > 0 {
        parts.push(format!("{m} minute{}", if m == 1 { "" } else { "s" }));
    }
    parts.push(format!("{sec} second{}", if sec == 1 { "" } else { "s" }));
    parts.join(" ")
}

#[cfg(test)]
mod html_tests {
    use super::*;

    #[test]
    fn html_lists_tracks_and_totals() {
        let a = Entry { path: "/m/a.mp3".into(), title: "A <b>".into(), artist: "X".into(), duration: Some(90.0), ..Default::default() };
        let b = Entry::remote("/media/radio/1".into(), "Station".into(), String::new(), None, true);
        let page = html(&[a, b]);
        assert!(page.contains("2 tracks in playlist, average track length: 1:30"));
        assert!(page.contains("Playlist length: 1 minute 30 seconds"));
        assert!(page.contains("<li>X - A &lt;b&gt; <span class=\"time\">(1:30)</span></li>"));
        assert!(page.contains("<li>Station</li>"));
        assert_eq!(length_text(3661.0), "1 hour 1 minute 1 second");
    }

    #[test]
    fn xml_playlists_may_write_letters_as_numbers() {
        let l = parse_xml("<media src=\"http://x/Don&#39;t &#xe9;t&amp;#39;.mp3\"/>", Path::new("/"));
        assert!(matches!(&l[..], [Listed::Link { url, .. }] if url == "http://x/Don't \u{e9}t&#39;.mp3"), "{l:?}");
    }

    #[test]
    fn shuffle_plays_every_song_once() {
        for _ in 0..50 {
            let mut p = Playlist { shuffle: true, ..Default::default() };
            p.set((0..10).map(|i| Entry { path: PathBuf::from(format!("/{i}.mp3")), ..Default::default() }).collect());
            p.pick(7);
            let mut seen = std::collections::BTreeSet::from([p.current]);
            for n in 0.. {
                if n == 3 {
                    // One picked by hand part way: the others still come.
                    let i = (0..10).find(|i| !seen.contains(i)).unwrap();
                    p.pick(i);
                } else if !p.next() {
                    break;
                }
                assert!(seen.insert(p.current), "{} played twice", p.current);
            }
            assert_eq!(seen.len(), 10);
        }
    }
}

#[cfg(test)]
mod saved_tests {
    use super::*;

    #[test]
    fn a_long_path_in_a_playlist_opens_at_once() {
        let t = std::time::Instant::now();
        for n in [1_000, 100_000] {
            assert_eq!(parse_m3u(&("a/".repeat(n) + "x.mp3"), Path::new("/nowhere/in/particular")).len(), 1);
        }
        assert!(t.elapsed().as_secs_f32() < 0.5, "{:?}", t.elapsed());
    }

    /// A CUE album saved as a playlist (LIST › Save list) and opened again.
    #[test]
    fn a_saved_cue_album_comes_back_as_it_was() {
        let dir = std::env::temp_dir().join(format!("gamp-cue-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut wav = b"RIFF\x24\x77\x01\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\0\x77\x01\0".to_vec();
        wav.resize(44 + 96_000, 0); // 6 s at 8 kHz
        std::fs::write(dir.join("album.wav"), wav).unwrap();
        std::fs::write(dir.join("album.cue"), "PERFORMER \"Band\"\nFILE \"album.wav\" WAVE\nTRACK 01 AUDIO\nTITLE \"One\"\nINDEX 01 00:00:00\nTRACK 02 AUDIO\nTITLE \"Two\"\nINDEX 01 00:02:00\nTRACK 03 AUDIO\nTITLE \"Three\"\nINDEX 01 00:04:00\n").unwrap();
        let mut app = crate::app::App::new(gamp_audio::OutputKind::Null, None).unwrap();
        app.data_dir = dir.join("data");
        app.playlist.set(crate::longform::entries(&dir.join("album.cue")));
        let show = |e: &[Entry]| e.iter().map(|e| (e.display(), e.start, e.end, e.duration)).collect::<Vec<_>>();
        let before = show(&app.playlist.entries);
        assert_eq!(before.len(), 3);
        let list = dir.join("saved.m3u8");
        std::fs::write(&list, app.m3u()).unwrap();
        let after: Vec<Entry> = read_list(&list).into_iter().map(crate::app::App::listed_entry).collect();
        let after = show(&after);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(after, before);
    }

    /// Opening somebody's preset library or skin leaves your own of the same name alone.
    #[test]
    fn imports_do_not_write_over_your_own() {
        use crate::eqf;
        let dir = std::env::temp_dir().join(format!("gamp-own-{}", std::process::id()));
        let data = dir.join("data");
        std::fs::create_dir_all(data.join("presets")).unwrap();
        std::fs::create_dir_all(data.join("skins")).unwrap();
        let p = |v: f32| eqf::write(&eqf::Preset { name: "Mine".into(), preamp: v, bands: [v; 10] });
        std::fs::write(data.join("presets/Mine.eqf"), p(6.0)).unwrap();
        std::fs::write(dir.join("other.q1"), p(-6.0)).unwrap();
        std::fs::write(data.join("skins/base.wsz"), b"my own skin").unwrap();
        std::fs::write(dir.join("base.wsz"), gamp_skin::DEFAULT_SKIN).unwrap();
        let mut app = crate::app::App::new(gamp_audio::OutputKind::Null, None).unwrap();
        app.data_dir = data.clone();
        // Twice: the same thing isn't kept twice.
        for _ in 0..2 {
            app.open_files(vec![dir.join("other.q1")], true);
            app.open_files(vec![dir.join("base.wsz")], true);
        }
        assert_eq!(app.skin_path, Some(data.join("skins/base (2).wsz")));
        let read = |f: &str| std::fs::read(data.join(f)).unwrap();
        assert!(read("presets/Mine.eqf") == p(6.0) && read("presets/Mine (2).eqf") == p(-6.0));
        assert!(read("skins/base.wsz") == b"my own skin" && read("skins/base (2).wsz") == gamp_skin::DEFAULT_SKIN);
        assert_eq!((std::fs::read_dir(data.join("presets")).unwrap().count(), std::fs::read_dir(data.join("skins")).unwrap().count()), (2, 2));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    /// A link without a name is its own title: never with the password or key in it.
    #[test]
    fn a_links_password_is_shown_nowhere() {
        let link = |url: &str| crate::app::App::listed_entry(Listed::Link { url: url.into(), title: url.into(), duration: None });
        let song = link("http://ann:hunter2@nas.example/My%20Music/Band%20-%20Song.mp3?key=hunter2");
        assert_eq!((song.artist.as_str(), song.title.as_str()), ("Band", "Song"));
        let station = link("https://ann:hunter2@radio.example/live?token=hunter2");
        assert_eq!((station.artist.as_str(), station.title.as_str()), ("", "radio.example"));
        assert!(!html(&[song, station]).contains("hunter2"));
        assert_eq!(named("What is this:// thing".into()), "What is this:// thing");
        assert_eq!(named("AC/DC - T.N.T.".into()), "AC/DC - T.N.T.");
        // Two addresses glued at a " - " by an older version.
        assert_eq!(named("http://ann:hunter2@nas.example/Band".into()), "nas.example");
    }
}
