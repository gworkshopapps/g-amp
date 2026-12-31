//! Turns an input into stereo f32 samples: anything Symphonia reads (MP3,
//! FLAC, AAC/M4A, Ogg Vorbis, Opus, WAV, AIFF, ALAC, WavPack, MKV/WebM
//! audio), or PCM that is already decoded (Spotify).

use crossbeam_channel::Receiver;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, AtomicU8, AtomicU64, Ordering};

use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::{Hint, Probe};
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream, ReadOnlySource};
use symphonia::core::meta::{MetadataOptions, StandardTag, Tag};
use symphonia::core::packet::Packet;
use symphonia::core::units::{Time, TimeBase};

/// Symphonia's own decoders plus Opus (libopus) and WavPack.
fn codecs() -> &'static CodecRegistry {
    static R: OnceLock<CodecRegistry> = OnceLock::new();
    R.get_or_init(|| {
        let mut r = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut r);
        r.register_audio_decoder::<symphonia_adapter_libopus::OpusDecoder>();
        r.register_audio_decoder::<symphonia_codec_wavpack::WavPackDecoder>();
        r
    })
}

fn probe() -> &'static Probe {
    static P: OnceLock<Probe> = OnceLock::new();
    P.get_or_init(|| {
        let mut p = Probe::new();
        symphonia::default::register_enabled_formats(&mut p);
        p.register_format::<symphonia_codec_wavpack::WavPackReader<'_>>();
        p
    })
}

/// So many damaged frames in a row (some 4 s) are a kind of sound we can't
/// play; once it has played, a hole in it can be longer (some 90 s).
const MOST_BAD: u32 = 200;
const MOST_BAD_LATER: u32 = 4000;

/// Damaged frames passed over since Gamp opened.
pub static DAMAGED: AtomicU64 = AtomicU64::new(0);

pub type Reopen = std::sync::Arc<dyn Fn(f64) -> anyhow::Result<Input> + Send + Sync>;

/// Something to play.
pub enum Input {
    /// A file on this computer.
    File(std::path::PathBuf),
    /// A file or stream to decode. `ext` ("mp3", "flac"...) helps detection;
    /// `duration` is used when the file doesn't say (fragmented MP4).
    /// `fragmented`: a fragmented MP4 stream (SoundCloud's AAC). Opened as
    /// if it couldn't seek, or the reader walks every fragment first: over
    /// HTTP, a request each, a minute for a long mix.
    /// `start`: the time the file begins at, when it's a stream's tail
    /// opened part way (see `reopen`). `reopen`: opens the same stream as a
    /// file beginning near a given time; a far seek then needs no walk
    /// through every fragment in between.
    Media { source: Box<dyn MediaSource>, ext: Option<String>, duration: Option<f64>, fragmented: bool, start: f64, reopen: Option<Reopen> },
    /// PCM decoded elsewhere: interleaved f32 chunks. `seek` jumps the
    /// producer; chunks after a seek must start at the new position.
    Pcm { rate: u32, channels: u16, duration: Option<f64>, chunks: Receiver<Vec<f32>>, seek: Option<Box<dyn FnMut(f64) + Send>> },
    /// Opened on the decoder thread when its turn comes (network sources:
    /// connecting must not hold up the window).
    Later(Box<dyn FnOnce() -> anyhow::Result<Input> + Send>),
}

impl Input {
    pub fn file(path: &std::path::Path) -> std::io::Result<Input> {
        std::fs::File::open(path)?;
        Ok(Input::File(path.into()))
    }

    /// An endless or unseekable stream (radio).
    pub fn stream(reader: impl std::io::Read + Send + Sync + 'static, ext: Option<String>) -> Input {
        Input::Media { source: Box::new(ReadOnlySource::new(reader)), ext, duration: None, fragmented: false, start: 0.0, reopen: None }
    }
}

/// What the player knows about the track being played.
#[derive(Clone, Debug, Default)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
    pub duration: Option<f64>,
    pub kbps: Option<u32>,
    pub seekable: bool,
}

pub enum Source {
    Media(Media),
    Pcm(Pcm),
}

pub struct Media {
    /// Always there; taken only while it's opened again (see `seek`).
    format: Option<Box<dyn FormatReader>>,
    ext: Option<String>,
    /// Read to the end (see `seek`).
    ended: bool,
    decoder: Box<dyn AudioDecoder>,
    params: AudioCodecParameters,
    track: u32,
    info: Format,
    buf: Vec<f32>,
    /// After an accurate seek: frames still to drop before the target.
    skip: u64,
    /// Damaged frames in a row.
    bad: u32,
    /// Something in it could be decoded.
    good: bool,
    /// ReplayGain, as a factor (1.0 when the file has none).
    gain: f32,
    /// The time this file begins at (a stream's tail), and how to open
    /// another beginning elsewhere.
    start: f64,
    reopen: Option<Reopen>,
    /// What its clock says at the start: not 0 in an Ogg recorded from the middle of a programme.
    begin: f64,
}

impl Media {
    fn reader(&mut self) -> &mut Box<dyn FormatReader> {
        self.format.as_mut().expect("reader")
    }

    /// Reads the file again from its start.
    fn from_the_start(&mut self) -> anyhow::Result<()> {
        let mut mss = self.format.take().expect("reader").into_inner();
        std::io::Seek::seek(&mut mss, std::io::SeekFrom::Start(0))?;
        let mut hint = Hint::new();
        if let Some(e) = self.ext.as_deref() {
            hint.with_extension(e);
        }
        self.format = Some(probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())?);
        self.next_stream()
    }

    fn most_bad(&self) -> u32 {
        if self.good { MOST_BAD_LATER } else { MOST_BAD }
    }

    fn is_mpeg(&mut self) -> bool {
        matches!(self.reader().format_info().short_name, "mp1" | "mp2" | "mp3")
    }

    /// A new stream began in the middle (Ogg radio does that at every title):
    /// its own track, and a decoder for it.
    fn next_stream(&mut self) -> anyhow::Result<()> {
        let (track, params) = audio_track(self.reader().as_ref())?;
        self.decoder = codecs().make_audio_decoder(&params, &AudioDecoderOptions::default())?;
        (self.track, self.params, self.skip) = (track, params, 0);
        Ok(())
    }

    /// An MP3's stated length can be short: two files joined say the first
    /// one's, and without a header it's guessed from the beginning. Symphonia
    /// cuts everything after it down to nothing; only the encoder's padding is
    /// to be cut.
    fn trust_no_end(&mut self, packet: &mut Packet) {
        if packet.trim_end.get() == 0 || !self.is_mpeg() {
            return;
        }
        let track = &self.reader().tracks()[0];
        let end = track.num_frames.unwrap_or(0) + u64::from(track.padding.unwrap_or(0));
        if packet.pts.get() >= end as i64 {
            packet.trim_end = Default::default();
        }
    }
}

fn audio_track(format: &dyn FormatReader) -> anyhow::Result<(u32, AudioCodecParameters)> {
    let found = format.tracks().iter().find_map(|t| Some((t.id, t.codec_params.as_ref()?.audio()?.clone())));
    found.ok_or_else(|| anyhow::anyhow!("no audio in this file"))
}

/// Where an MP3's first frame should be, and whether its header's length
/// covers the file. None: there is no such header.
fn xing(file: &mut std::fs::File) -> Option<(u64, bool)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut h = [0u8; 10];
    file.read_exact(&mut h).ok()?;
    let start = if &h[..3] == b"ID3" { 10 + h[6..].iter().fold(0u64, |n, b| n << 7 | u64::from(b & 0x7f)) } else { 0 };
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut f = Vec::new();
    file.take(256).read_to_end(&mut f).ok()?;
    let at = f.windows(4).take(60).position(|w| w == b"Xing" || w == b"Info")?;
    let word = |n: usize| f.get(at + n..at + n + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let bytes = word(4).filter(|flags| flags & 3 == 3).and_then(|_| word(12)).map(u64::from);
    let len = file.metadata().ok()?.len().saturating_sub(start);
    Some((start, bytes.is_some_and(|b| len <= b + b / 50 + 1024)))
}

/// An MP3's length in seconds, counted frame by frame without decoding.
/// ponytail: a second at most (a slow network drive), then what it says is taken.
fn counted(path: &std::path::Path) -> Option<f64> {
    let source = PastTag::wrap(Box::new(std::fs::File::open(path).ok()?), Some("mp3"));
    let Source::Media(mut m) = Source::open(Input::stream(source, Some("mp3".into()))).ok()? else { return None };
    // (To where the last one ends: they are all as long.)
    let (since, mut last, mut end) = (std::time::Instant::now(), 0, 0);
    while let Ok(Some(p)) = m.reader().next_packet() {
        (end, last) = (2 * p.pts.get() - last, p.pts.get());
        if since.elapsed().as_secs() >= 1 {
            return None;
        }
    }
    Some(end as f64 / f64::from(m.info.rate))
}

pub struct Pcm {
    chunks: Receiver<Vec<f32>>,
    seek: Option<Box<dyn FnMut(f64) + Send>>,
    info: Format,
}

/// Says it can't seek until the reader is open (see `Input::Media`).
struct Opening {
    inner: Box<dyn MediaSource>,
    opening: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl std::io::Read for Opening {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

impl std::io::Seek for Opening {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(to)
    }
}

impl MediaSource for Opening {
    fn is_seekable(&self) -> bool {
        !self.opening.load(std::sync::atomic::Ordering::Relaxed) && self.inner.is_seekable()
    }
    fn byte_len(&self) -> Option<u64> {
        self.inner.byte_len()
    }
}

/// A file read from past an ID3v2 tag symphonia refuses outright (a
/// version it doesn't know, 2.2's compression, or an extended header that
/// isn't one): it fails the whole file over the tag, and the audio behind it
/// is fine. Positions count from the end of the tag. Only the tag's headers
/// matter: symphonia passes over frames it can't read.
struct PastTag {
    inner: Box<dyn MediaSource>,
    base: u64,
}

impl PastTag {
    fn wrap(mut inner: Box<dyn MediaSource>, ext: Option<&str>) -> Box<dyn MediaSource> {
        // (Only there: behind an MP3's big cover it would be another request to the server.)
        let mp4 = ext.is_some_and(|e| matches!(e, "m4a" | "m4b" | "mp4" | "m4p" | "alac"));
        let mut h = [0u8; 16];
        let base = match std::io::Read::read_exact(&mut inner, &mut h) {
            Ok(()) => refused_id3(&h).or_else(|| {
                if !mp4 {
                    return None;
                }
                // An MP4 behind a tag: symphonia counts its places from the start of the file.
                let end = id3_len(&h)?;
                let mut next = [0u8; 8];
                std::io::Seek::seek(&mut inner, std::io::SeekFrom::Start(end)).ok()?;
                std::io::Read::read_exact(&mut inner, &mut next).ok()?;
                (&next[4..] == b"ftyp").then_some(end)
            }),
            Err(_) => None,
        };
        let start = base.unwrap_or(0);
        if std::io::Seek::seek(&mut inner, std::io::SeekFrom::Start(start)).is_err() {
            return inner;
        }
        match base {
            Some(base) => Box::new(PastTag { inner, base }),
            None => inner,
        }
    }
}

/// The length of an ID3v2 tag symphonia won't read, from its header
/// and the start of its extended header (some taggers set that flag and write none).
fn refused_id3(h: &[u8; 16]) -> Option<u64> {
    let (version, marked) = (h[3], h[5] & 0x40 != 0);
    let refused = match version {
        2 => marked,
        3 => marked && !matches!(h[10..14], [0, 0, 0, 6 | 10]),
        // The "update" flag, as the standard writes it, is refused too.
        4 => marked && (h[14] != 1 || h[15] & 0x40 != 0),
        _ => true,
    };
    id3_len(h).filter(|_| refused)
}

/// Where an ID3v2 tag ends.
fn id3_len(h: &[u8; 16]) -> Option<u64> {
    if &h[..3] != b"ID3" || h[3] == 0xff || h[6..10].iter().any(|b| b & 0x80 != 0) {
        return None;
    }
    Some(10 + h[6..10].iter().fold(0u64, |n, b| n << 7 | u64::from(*b)))
}

/// A file, with the sizes in a WAV's or AIFF's header put right where they
/// were never written (the recorder lost its power, or wrote into a pipe).
fn from_disk(path: &std::path::Path) -> std::io::Result<Box<dyn MediaSource>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mut head = Vec::new();
    f.by_ref().take(64 << 10).read_to_end(&mut head)?;
    f.seek(SeekFrom::Start(0))?;
    let big = match (head.get(..4), head.get(8..12)) {
        (Some(b"RIFF"), Some(b"WAVE")) => false,
        (Some(b"FORM"), Some(b"AIFF" | b"AIFC")) => true,
        _ => return Ok(Box::new(f)),
    };
    let read = |at: usize| head.get(at..at + 4).map(|b| b.try_into().unwrap()).map(|b| if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) });
    let bytes = |n: u64| if big { (n.min(u64::from(u32::MAX)) as u32).to_be_bytes() } else { (n.min(u64::from(u32::MAX)) as u32).to_le_bytes() };
    let unset = |n: Option<u32>| matches!(n, Some(0 | 0xffff_ffff | 0x7fff_ffff..=0x8000_0000));
    let mut fix = Vec::new();
    if unset(read(4)) {
        fix.push((4u64, bytes(len.saturating_sub(8))));
    }
    // Chunk by chunk to the sound, which is the last one without a size.
    let (mut at, mut frame, mut count) = (12usize, 0u64, None);
    while let Some(size) = read(at + 4) {
        match &head[at..at + 4] {
            b"COMM" => {
                let two = |n: usize| head.get(n..n + 2).map_or(0, |b| u64::from(u16::from_be_bytes([b[0], b[1]])));
                frame = two(at + 8) * two(at + 14).div_ceil(8);
                count = Some(at + 10).filter(|c| unset(read(*c)));
            }
            b"data" | b"SSND" => {
                let sound = len.saturating_sub(at as u64 + 8);
                if unset(Some(size)) {
                    fix.push((at as u64 + 4, bytes(sound)));
                }
                if let Some(c) = count.filter(|_| frame > 0) {
                    fix.push((c as u64, bytes(sound.saturating_sub(8) / frame)));
                }
                break;
            }
            _ => {}
        }
        at += 8 + size as usize + (size as usize & 1);
    }
    Ok(if fix.is_empty() { Box::new(f) } else { Box::new(Mended { inner: f, pos: 0, len, fix }) })
}

/// A file read with a few numbers in it replaced.
struct Mended {
    inner: std::fs::File,
    pos: u64,
    len: u64,
    fix: Vec<(u64, [u8; 4])>,
}

impl std::io::Read for Mended {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = std::io::Read::read(&mut self.inner, buf)?;
        for (at, new) in &self.fix {
            for (i, b) in new.iter().enumerate() {
                if let Some(old) = (at + i as u64).checked_sub(self.pos).and_then(|o| buf[..n].get_mut(o as usize)) {
                    *old = *b;
                }
            }
        }
        self.pos += n as u64;
        Ok(n)
    }
}

impl std::io::Seek for Mended {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.pos = std::io::Seek::seek(&mut self.inner, to)?;
        Ok(self.pos)
    }
}

impl MediaSource for Mended {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

/// A file's length by going through it without decoding (a second at most).
fn walked(path: &std::path::Path, ext: Option<&str>) -> Option<f64> {
    let source = Input::Media { source: from_disk(path).ok()?, ext: ext.map(Into::into), duration: None, fragmented: false, start: 0.0, reopen: None };
    let Source::Media(mut m) = Source::open(source).ok()? else { return None };
    let id = m.track;
    let tb = m.reader().tracks().iter().find(|t| t.id == id)?.time_base?;
    let (since, mut first, mut end) = (std::time::Instant::now(), None, 0);
    while let Ok(Some(p)) = m.reader().next_packet() {
        if p.track_id == id {
            first.get_or_insert(p.pts.get());
            end = end.max(p.pts.get() + p.dur.get() as i64);
        }
        if since.elapsed().as_secs() >= 1 {
            return None;
        }
    }
    let ticks = end - first?;
    Some(ticks as f64 * f64::from(tb.numer.get()) / f64::from(tb.denom.get())).filter(|d| *d > 0.0)
}

/// Seconds up to the last whole page of an Ogg file, by its sample count.
fn last_page(path: &std::path::Path, rate: u32) -> Option<f64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    // (A page is 64 KB at most.)
    let from = f.metadata().ok()?.len().saturating_sub(256 << 10);
    let mut end = Vec::new();
    f.seek(SeekFrom::Start(from)).ok()?;
    f.take(256 << 10).read_to_end(&mut end).ok()?;
    let count = |w: &[u8]| w.starts_with(b"OggS\0").then(|| i64::from_le_bytes(w[6..14].try_into().unwrap())).filter(|n| *n > 0);
    let samples = end.windows(14).rev().find_map(count)?;
    Some(samples as f64 / f64::from(rate.max(1))).filter(|d| *d < 1e6)
}

impl std::io::Read for PastTag {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

impl std::io::Seek for PastTag {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        let to = match to {
            std::io::SeekFrom::Start(n) => std::io::SeekFrom::Start(self.base + n),
            other => other,
        };
        Ok(self.inner.seek(to)?.saturating_sub(self.base))
    }
}

impl MediaSource for PastTag {
    fn is_seekable(&self) -> bool {
        self.inner.is_seekable()
    }
    fn byte_len(&self) -> Option<u64> {
        self.inner.byte_len().map(|n| n.saturating_sub(self.base))
    }
}

impl Source {
    pub fn open(input: Input) -> anyhow::Result<Source> {
        match input {
            Input::Later(open) => Source::open(open()?),
            Input::File(path) => {
                let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase());
                let media = |source, duration, fragmented| Input::Media { source, ext: ext.clone(), duration, fragmented, start: 0.0, reopen: None };
                let mut plain = Source::open(media(from_disk(&path)?, None, false))?;
                let Source::Media(m) = &mut plain else { return Ok(plain) };
                if m.info.duration.is_none() && m.reader().format_info().short_name == "ogg" {
                    // Cut short, or a page is damaged: as long as its last whole page says.
                    if let Some(d) = last_page(&path, m.info.rate).map(|d| d - m.begin).filter(|d| *d > 0.0) {
                        return Source::open(media(Box::new(std::fs::File::open(&path)?), Some(d), false));
                    }
                }
                if !m.is_mpeg() {
                    // Written through a pipe, or in pieces: no length in it, so it's looked for.
                    if m.info.duration.is_none() {
                        let gain = m.gain;
                        if let Some(Ok(Source::Media(mut m))) = walked(&path, ext.as_deref()).map(|d| Source::open(media(from_disk(&path)?, Some(d), false))) {
                            m.gain = gain;
                            return Ok(Source::Media(m));
                        }
                    }
                    return Ok(plain);
                }
                let header = xing(&mut std::fs::File::open(&path)?);
                if header.is_some_and(|(_, covers)| covers) {
                    return Ok(plain);
                }
                let (Some(real), told) = (counted(&path), m.info.duration.unwrap_or(0.0)) else { return Ok(plain) };
                if (real - told).abs() < 0.5 + told / 100.0 {
                    return Ok(plain);
                }
                // Opened again so that the reader has no wrong end of its own:
                // from just inside the header's frame (it goes on to the next),
                // or, without one, as if it couldn't seek, when it doesn't guess.
                let mut file: Box<dyn MediaSource> = Box::new(std::fs::File::open(&path)?);
                file = match header {
                    Some((start, _)) => {
                        std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(start + 4))?;
                        Box::new(PastTag { inner: file, base: start + 4 })
                    }
                    None => PastTag::wrap(file, ext.as_deref()),
                };
                let gain = m.gain;
                let Ok(Source::Media(mut m)) = Source::open(media(file, Some(real), true)) else { return Ok(plain) };
                m.gain = gain;
                Ok(Source::Media(m))
            }
            Input::Pcm { rate, channels, duration, chunks, seek } => Ok(Source::Pcm(Pcm {
                chunks,
                info: Format { rate, channels, duration, kbps: Some(rate * channels as u32 * 16 / 1000), seekable: seek.is_some() },
                seek,
            })),
            Input::Media { source, ext, duration: told, fragmented, start, reopen } => {
                let seekable = source.is_seekable();
                let source = if seekable && !fragmented { PastTag::wrap(source, ext.as_deref()) } else { source };
                let bytes = source.byte_len();
                let opening = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(fragmented));
                let source: Box<dyn MediaSource> = if fragmented { Box::new(Opening { inner: source, opening: opening.clone() }) } else { source };
                let mss = MediaSourceStream::new(source, Default::default());
                let mut hint = Hint::new();
                if let Some(e) = ext.as_deref() {
                    hint.with_extension(e);
                }
                let mut format = probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default()).map_err(|e| no_format(e, bytes))?;
                opening.store(false, std::sync::atomic::Ordering::Relaxed);
                // Every revision: tags ahead of the container (ID3v2) and the container's own.
                let mut tags: Vec<Tag> = Vec::new();
                loop {
                    let mut m = format.metadata();
                    if let Some(r) = m.current() {
                        tags.extend(r.media.tags.iter().cloned());
                        tags.extend(r.per_track.iter().flat_map(|t| t.metadata.tags.iter().cloned()));
                    }
                    if m.is_latest() {
                        break;
                    }
                    m.pop();
                }
                let gain = replay_gain(&tags);
                let (id, params) = audio_track(format.as_ref())?;
                let track = format.tracks().iter().find(|t| t.id == id).expect("just found");
                let decoder = codecs().make_audio_decoder(&params, &AudioDecoderOptions::default())?;
                let rate = believable(params.sample_rate.unwrap_or(44100))?;
                let exact = track.time_base.zip(track.duration).and_then(|(tb, d)| tb.calc_duration(d)).map(|t| t.as_secs_f64());
                // MKV/WebM give the length for the whole file only.
                let media = format.media_info();
                let exact = exact.or(media.time_base.zip(media.duration).and_then(|(tb, d)| tb.calc_duration(d)).map(|t| t.as_secs_f64()));
                let ogg = format.format_info().short_name == "ogg";
                let begin = track.time_base.filter(|_| ogg).and_then(|tb| tb.calc_time(track.start_ts)).map_or(0.0, |t| t.as_secs_f64().max(0.0));
                let exact = exact.map(|d| d - begin);
                let (exact, told) = (exact.filter(|d| *d > 0.0), told.filter(|d| *d > 0.0));
                // A fragmented stream's own length is only its first fragment's.
                let duration = if fragmented { told.or(exact) } else { exact.or(told) };
                let kbps = match (bytes, duration) {
                    (Some(b), Some(d)) if d > 0.5 => Some((b as f64 * 8.0 / d / 1000.0).round() as u32),
                    _ => params.bits_per_coded_sample.map(|b| b * rate * params.channels.as_ref().map(|c| c.count() as u32).unwrap_or(2) / 1000),
                };
                let info = Format {
                    rate,
                    channels: params.channels.as_ref().map(|c| c.count() as u16).unwrap_or(2),
                    duration,
                    kbps,
                    seekable: seekable && duration.is_some(),
                };
                Ok(Source::Media(Media { track: id, params, format: Some(format), ext, ended: false, decoder, info, buf: Vec::new(), skip: 0, bad: 0, good: false, gain, start, reopen, begin }))
            }
        }
    }

    pub fn info(&self) -> &Format {
        match self {
            Source::Media(m) => &m.info,
            Source::Pcm(p) => &p.info,
        }
    }

    /// The next stereo samples; `Ok(None)` at the end.
    pub fn next(&mut self, out: &mut Vec<f32>) -> anyhow::Result<Option<()>> {
        out.clear();
        match self {
            Source::Pcm(p) => match p.chunks.recv() {
                Ok(chunk) => {
                    to_stereo(&chunk, p.info.channels as usize, out);
                    sane(out);
                    Ok(Some(()))
                }
                Err(_) => Ok(None),
            },
            Source::Media(m) => loop {
                anyhow::ensure!(m.format.is_some(), "the file couldn't be read again");
                let mut packet = match m.reader().next_packet() {
                    Ok(Some(p)) => p,
                    Ok(None) => {
                        m.ended = true;
                        // Every frame refused: a kind the decoder can't do, not a song without a sound.
                        anyhow::ensure!(m.good || m.bad == 0, "nothing in it could be decoded");
                        return Ok(None);
                    }
                    Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                        m.ended = true;
                        anyhow::ensure!(m.good || m.bad == 0, "nothing in it could be decoded");
                        return Ok(None);
                    }
                    Err(SymError::ResetRequired) => {
                        m.next_stream()?;
                        continue;
                    }
                    // Half a frame that looks like another kind of header (a radio station
                    // after a new connection): the reader is past it and goes on.
                    Err(SymError::DecodeError(_) | SymError::Unsupported(_)) if m.bad < m.most_bad() => {
                        DAMAGED.fetch_add(1, Ordering::Relaxed);
                        m.bad += 1;
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                if packet.track_id != m.track {
                    continue;
                }
                m.trust_no_end(&mut packet);
                let mut went = m.decoder.decode(&packet).map(|_| ());
                // From mono to stereo or to another rate in the middle (an advert in
                // a podcast): symphonia's MP3 decoder stays with what it began with.
                if matches!(went, Err(SymError::DecodeError(why)) if why.contains("signal spec")) {
                    m.decoder = codecs().make_audio_decoder(&m.params, &AudioDecoderOptions::default())?;
                    went = m.decoder.decode(&packet).map(|_| ());
                }
                match went {
                    Ok(()) => (m.bad, m.good) = (0, true),
                    // A damaged frame: skip it, as players do. The AAC and ALAC decoders
                    // call it the end of the data or not supported; only when nothing
                    // but that comes is it what it says.
                    Err(e @ (SymError::DecodeError(_) | SymError::IoError(_) | SymError::Unsupported(_))) => {
                        DAMAGED.fetch_add(1, Ordering::Relaxed);
                        m.bad += 1;
                        if m.bad > m.most_bad() && !matches!(e, SymError::DecodeError(_)) {
                            return Err(e.into());
                        }
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                }
                let decoded = m.decoder.last_decoded();
                if decoded.frames() == 0 {
                    continue;
                }
                // Some streams change rate or channels mid-way.
                let spec = decoded.spec().clone();
                m.info.rate = believable(spec.rate())?;
                let ch = spec.channels().count();
                m.info.channels = ch as u16;
                decoded.copy_to_vec_interleaved(&mut m.buf);
                let mut samples = &m.buf[..];
                if m.skip > 0 {
                    let drop = (m.skip as usize).min(samples.len() / ch);
                    samples = &samples[drop * ch..];
                    m.skip -= drop as u64;
                    if samples.is_empty() {
                        continue;
                    }
                }
                to_stereo(samples, ch, out);
                if m.gain != 1.0 {
                    out.iter_mut().for_each(|s| *s *= m.gain);
                }
                sane(out);
                return Ok(Some(()));
            },
        }
    }

    /// Jumps to `secs`, to the sample.
    pub fn seek(&mut self, secs: f64) -> anyhow::Result<()> {
        match self {
            Source::Pcm(p) => {
                if let Some(f) = p.seek.as_mut() {
                    // Drop what was produced for the old position.
                    while p.chunks.try_recv().is_ok() {}
                    f(secs);
                }
                Ok(())
            }
            Source::Media(m) => {
                if !m.info.seekable {
                    anyhow::bail!("this stream can't seek");
                }
                anyhow::ensure!(m.format.is_some(), "the file couldn't be read again");
                let secs = secs.max(0.0);
                if let Some(reopen) = m.reopen.clone() {
                    // A file beginning near there: a short way to walk.
                    if let Source::Media(mut n) = Source::open(reopen(secs)?)? {
                        // Its timestamps count from the track's start (fragmented
                        // MP4) or from this file's: the first packet tells.
                        let track = n.track;
                        let tb = n.reader().tracks().iter().find(|t| t.id == track).and_then(|t| t.time_base);
                        let first = n.reader().next_packet().ok().flatten().zip(tb).and_then(|(p, tb)| tb.calc_time(p.pts)).map(|t| t.as_secs_f64());
                        let absolute = first.is_some_and(|f| n.start > 0.0 && (f - n.start).abs() < 15.0);
                        let target = if absolute { secs } else { (secs - n.start).max(0.0) };
                        let to = n.reader().seek(SeekMode::Accurate, SeekTo::Time { time: time(target), track_id: Some(track) })?;
                        n.decoder.reset();
                        n.skip = short(&to, tb, n.info.rate);
                        log::debug!("reopened at {:.1}s (first packet {:?}s, {}): seek to {target:.1}s landed {} frames short", n.start, first, if absolute { "absolute" } else { "relative" }, n.skip);
                        n.info = m.info.clone();
                        n.reopen = Some(reopen);
                        *m = n;
                        return Ok(());
                    }
                }
                // Symphonia takes ADPCM's samples for its blocks and lands far past
                // the end: from the start, then, and through what comes before.
                use symphonia::core::codecs::audio::well_known::{CODEC_ID_ADPCM_IMA_WAV, CODEC_ID_ADPCM_MS};
                if matches!(m.params.codec, CODEC_ID_ADPCM_IMA_WAV | CODEC_ID_ADPCM_MS) {
                    m.from_the_start()?;
                    m.ended = false;
                    m.skip = (secs * f64::from(m.info.rate)) as u64;
                    return Ok(());
                }
                // MP4 and CAF readers can't seek once they've read to the end, and WebM's
                // keeps what it had read for the old place.
                let webm = m.reader().format_info().short_name == "matroska";
                if std::mem::take(&mut m.ended) && !m.is_mpeg() || webm {
                    m.from_the_start()?;
                }
                let track = m.track;
                let secs = secs + m.begin;
                let at = || SeekTo::Time { time: time(secs), track_id: Some(track) };
                let mut to = m.reader().seek(SeekMode::Accurate, at());
                // The MP3 reader stops at junk that looks like a frame header (a tag or
                // a picture between frames), which playing passes over. It has read past
                // it, so asking again goes on from there.
                // ponytail: 10,000 such places in one seek, then it's an error as before.
                let mpeg = m.is_mpeg() || m.reader().format_info().short_name == "aac";
                for _ in 0..10_000 {
                    if !mpeg || !matches!(to, Err(SymError::DecodeError(_) | SymError::Unsupported(_))) {
                        break;
                    }
                    to = m.reader().seek(SeekMode::Accurate, at());
                }
                let mut to = to?;
                // WebM's lands up to a cluster past it: from further back, then.
                let wanted = to.required_ts;
                for back in [6.0, 20.0, 60.0, f64::MAX] {
                    if to.actual_ts <= wanted {
                        break;
                    }
                    m.from_the_start()?;
                    to = m.reader().seek(SeekMode::Accurate, SeekTo::Time { time: time(secs - back), track_id: Some(track) })?;
                }
                to.required_ts = wanted;
                let tb = m.reader().tracks().iter().find(|t| t.id == track).and_then(|t| t.time_base);
                m.decoder.reset();
                m.skip = short(&to, tb, m.info.rate);
                Ok(())
            }
        }
    }
}

/// Whether two files hold the same sound: every packet of it, as the player
/// reads them, byte for byte (nothing is decoded).
pub fn same_sound(a: &std::path::Path, b: &std::path::Path) -> anyhow::Result<bool> {
    let open = |p: &std::path::Path| {
        let Source::Media(m) = Source::open(Input::file(p)?)? else { anyhow::bail!("no file") };
        Ok(m)
    };
    let (mut a, mut b) = (open(a)?, open(b)?);
    if a.info.rate != b.info.rate || a.info.channels != b.info.channels {
        return Ok(false);
    }
    let mut any = false;
    loop {
        let next = |m: &mut Media| loop {
            match m.reader().next_packet() {
                Ok(Some(p)) if p.track_id != m.track => {}
                Ok(p) => return Ok(p.map(|p| (p.pts, p.data))),
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
                Err(e) => return Err(e),
            }
        };
        match (next(&mut a)?, next(&mut b)?) {
            (None, None) => return Ok(any),
            (x, y) if x == y => any = true,
            _ => return Ok(false),
        }
    }
}

/// A damaged file can claim any sample rate: 0 has no way to be converted, and
/// millions take minutes and gigabytes to convert. The highest real ones are 768,000.
fn believable(rate: u32) -> anyhow::Result<u32> {
    anyhow::ensure!((100..=1_536_000).contains(&rate), "malformed file: a sample rate of {rate} Hz");
    Ok(rate)
}

/// Symphonia's "core (probe): no suitable format reader found", in words that
/// say what is wrong: an empty file, or one that isn't music whatever its name says.
fn no_format(e: SymError, bytes: Option<u64>) -> anyhow::Error {
    match e {
        SymError::Unsupported(_) if bytes == Some(0) => anyhow::anyhow!("this file is empty"),
        SymError::Unsupported(why) if why.starts_with("core (probe)") => anyhow::anyhow!("no audio Gamp can read in this file"),
        e => e.into(),
    }
}

fn time(secs: f64) -> Time {
    Time::try_from_secs_f64(secs.max(0.0)).unwrap_or_default()
}

/// Frames between where a seek landed and where it was asked to go.
/// (Timestamps count frames in most files, milliseconds in WebM and MKV.)
fn short(to: &symphonia::core::formats::SeekedTo, tb: Option<TimeBase>, rate: u32) -> u64 {
    let ticks = to.required_ts.get().saturating_sub(to.actual_ts.get()).max(0) as u64;
    match tb {
        Some(tb) if tb.numer.get() != 1 || tb.denom.get() != rate => (ticks as f64 * f64::from(tb.numer.get()) / f64::from(tb.denom.get()) * f64::from(rate)).round() as u64,
        _ => ticks,
    }
}

/// ReplayGain: 0 off, 1 track, 2 album (track when a file has no album
/// gain); the level adjustment in tenths of a dB. Read when a file opens.
static RG_MODE: AtomicU8 = AtomicU8::new(1);
static RG_PREAMP: AtomicI32 = AtomicI32::new(0);

pub fn set_replay_gain(mode: u8, preamp_db: f32) {
    RG_MODE.store(mode.min(2), Ordering::Relaxed);
    RG_PREAMP.store((preamp_db.clamp(-15.0, 15.0) * 10.0).round() as i32, Ordering::Relaxed);
}

/// The file's ReplayGain as a factor, held under its peak so it never
/// clips. Tag names vary in case (TXXX frames, MP4 freeform atoms), so
/// they're matched by name as well as by symphonia's standard key.
fn replay_gain(tags: &[Tag]) -> f32 {
    let mode = RG_MODE.load(Ordering::Relaxed);
    if mode == 0 {
        return 1.0;
    }
    let find = |name: &str| {
        tags.iter()
            .find_map(|t| match &t.std {
                Some(StandardTag::ReplayGainTrackGain(v)) if name == "replaygain_track_gain" => Some(v.to_string()),
                Some(StandardTag::ReplayGainTrackPeak(v)) if name == "replaygain_track_peak" => Some(v.to_string()),
                Some(StandardTag::ReplayGainAlbumGain(v)) if name == "replaygain_album_gain" => Some(v.to_string()),
                Some(StandardTag::ReplayGainAlbumPeak(v)) if name == "replaygain_album_peak" => Some(v.to_string()),
                _ => t.raw.key.to_ascii_lowercase().ends_with(name).then(|| t.raw.value.to_string()),
            })
            .and_then(|v| v.split_whitespace().next()?.parse::<f32>().ok())
            .filter(|v| v.is_finite())
    };
    let album = (mode == 2).then(|| find("replaygain_album_gain").map(|g| (g, find("replaygain_album_peak")))).flatten();
    let Some((db, peak)) = album.or_else(|| find("replaygain_track_gain").map(|g| (g, find("replaygain_track_peak")))) else { return 1.0 };
    let db = db + RG_PREAMP.load(Ordering::Relaxed) as f32 / 10.0;
    let gain = 10f32.powf(db.clamp(-24.0, 12.0) / 20.0);
    match peak {
        Some(peak) if peak > 0.0 => gain.min(1.0 / peak),
        _ => gain,
    }
}

/// A damaged float file can hold samples that aren't numbers; one would stay
/// in the equalizer's memory and silence everything after it.
fn sane(samples: &mut [f32]) {
    samples.iter_mut().for_each(|s| *s = if s.is_finite() { s.clamp(-16.0, 16.0) } else { 0.0 });
}

/// Interleaved audio with any channel count to stereo.
pub fn to_stereo(samples: &[f32], channels: usize, out: &mut Vec<f32>) {
    match channels {
        0 => {}
        1 => out.extend(samples.iter().flat_map(|s| [*s, *s])),
        2 => out.extend_from_slice(samples),
        // Front and back, left and right.
        4 => out.extend(samples.chunks_exact(4).flat_map(|f| [f[0] + f[2] * 0.7071, f[1] + f[3] * 0.7071])),
        n => {
            // L, R, and a share of the centre and of the speakers at the back and
            // sides, which come in pairs (after the bass one, where there is one).
            let pairs = match n {
                5 => 3,
                7 => 5, // (one at the back, in the middle, before them)
                _ => 4,
            };
            for f in samples.chunks_exact(n) {
                let middle = f[2] + if n == 7 { f[4] } else { 0.0 };
                let (mut l, mut r) = (middle, middle);
                for p in f.get(pairs..).unwrap_or_default().chunks_exact(2) {
                    l += p[0];
                    r += p[1];
                }
                out.push(f[0] + l * 0.7071);
                out.push(f[1] + r * 0.7071);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symphonia::core::meta::RawTag;

    fn tag(key: &str, v: &str) -> Tag {
        Tag::new(RawTag::new(key, v))
    }

    #[test]
    fn refused_id3_tags_are_skipped() {
        let h = |v: u8, f: u8| [b'I', b'D', b'3', v, 0, f, 0, 0, 1, 2, 0, 0, 0, 6, 1, 0];
        assert_eq!(refused_id3(&h(5, 0)), Some(10 + 130));
        assert_eq!(refused_id3(&h(2, 0x40)), Some(140));
        assert_eq!(refused_id3(&h(2, 0)), None);
        assert_eq!(refused_id3(&h(3, 0x40)), None);
        assert_eq!(refused_id3(b"fLaC\0\0\0\x22\0\0\0\0\0\0\0\0"), None);
    }

    /// `n` silent MPEG 1 Layer 3 frames (128 kbps, 44.1 kHz).
    fn mp3(n: usize) -> Vec<u8> {
        let mut frame = vec![0u8; 417];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        frame.repeat(n)
    }

    fn open(bytes: Vec<u8>) -> anyhow::Result<Source> {
        let source = Box::new(std::io::Cursor::new(bytes));
        Source::open(Input::Media { source, ext: Some("mp3".into()), duration: None, fragmented: false, start: 0.0, reopen: None })
    }

    /// An ID3v2 tag with the extended header flag set and `body` after its header.
    fn extended(version: u8, body: &[u8]) -> Vec<u8> {
        let mut t = vec![b'I', b'D', b'3', version, 0, 0x40, 0, 0, 0, 100];
        t.extend_from_slice(body);
        t.resize(110, 0);
        t
    }

    #[test]
    fn a_bad_extended_header_does_not_refuse_the_mp3() {
        let tags = [
            // The flag set with no such header: the first frame is where it should be.
            extended(3, b"TIT2\0\0\0\x05\0\0\0Song"),
            extended(4, b"TIT2\0\0\0\x05\0\0\0Song"),
            // 2.4's "update" flag as the standard writes it (no data).
            extended(4, &[0, 0, 0, 7, 1, 0x40, 0]),
            // Good ones.
            extended(3, &[0, 0, 0, 6, 0, 0, 0, 0, 0, 0]),
            extended(4, &[0, 0, 0, 6, 1, 0]),
        ];
        for (i, mut file) in tags.into_iter().enumerate() {
            file.extend(mp3(50));
            let mut s = open(file).unwrap_or_else(|e| panic!("tag {i}: {e}"));
            assert!(matches!(s.next(&mut Vec::new()), Ok(Some(()))), "tag {i}");
        }
    }

    #[test]
    fn seeks_past_junk_inside_an_mp3() {
        // Between the frames: words that look like a frame header but aren't one.
        let mut file = mp3(100);
        for _ in 0..20 {
            file.extend_from_slice(&[0xff, 0xfd, 0x10, 0x00, 0, 0, 0, 0]);
        }
        file.extend(mp3(100));
        let mut s = open(file).unwrap();
        let end = s.info().duration.unwrap();
        s.seek(end * 0.75).unwrap();
        assert!(matches!(s.next(&mut Vec::new()), Ok(Some(()))));
        s.seek(0.5).unwrap();
        assert!(matches!(s.next(&mut Vec::new()), Ok(Some(()))));
    }

    #[test]
    fn a_made_up_sample_rate_is_refused() {
        let wav = |rate: u32| {
            let mut f = b"RIFF\x24\x10\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
            f.extend(rate.to_le_bytes());
            f.extend(rate.wrapping_mul(2).to_le_bytes());
            f.extend(b"\x02\0\x10\0data\0\x10\0\0");
            f.resize(44 + 4096, 0);
            open(f)
        };
        assert!(wav(44_100).is_ok() && wav(768_000).is_ok());
        for bad in [0, 1, u32::MAX, 4_144_016_452] {
            assert!(wav(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_file_without_audio_says_so() {
        let error = |bytes: Vec<u8>| {
            let source = Box::new(std::io::Cursor::new(bytes));
            let input = Input::Media { source, ext: Some("mp3".into()), duration: None, fragmented: false, start: 0.0, reopen: None };
            Source::open(input).err().expect("nothing to play").to_string()
        };
        assert_eq!(error(Vec::new()), "this file is empty");
        assert_eq!(error(b"<html>Not here</html>".repeat(100)), "no audio Gamp can read in this file");
        assert_eq!(error(vec![0; 4096]), "no audio Gamp can read in this file");
    }

    #[test]
    fn replay_gain_from_tags() {
        assert_eq!(replay_gain(&[]), 1.0);
        let g = replay_gain(&[tag("TXXX:replaygain_track_gain", "-6.02 dB")]);
        assert!((g - 0.5).abs() < 0.01, "{g}");
        // +6 dB would clip a peak of 0.8: held at 1/0.8.
        let g = replay_gain(&[tag("----:com.apple.iTunes:REPLAYGAIN_TRACK_GAIN", "+6.0 dB"), tag("REPLAYGAIN_TRACK_PEAK", "0.8")]);
        assert!((g - 1.25).abs() < 0.001, "{g}");
        assert_eq!(replay_gain(&[tag("REPLAYGAIN_TRACK_GAIN", "loud")]), 1.0);
        // Album mode, the level, and off (one test: the setting is global).
        let both = [tag("REPLAYGAIN_TRACK_GAIN", "-6.02 dB"), tag("REPLAYGAIN_ALBUM_GAIN", "-12.04 dB")];
        set_replay_gain(2, 0.0);
        assert!((replay_gain(&both) - 0.25).abs() < 0.01);
        assert!((replay_gain(&both[..1]) - 0.5).abs() < 0.01, "no album gain: the track's");
        set_replay_gain(1, 6.02);
        assert!((replay_gain(&both) - 1.0).abs() < 0.01);
        set_replay_gain(0, 0.0);
        assert_eq!(replay_gain(&both), 1.0);
        set_replay_gain(1, 0.0);
    }
}
