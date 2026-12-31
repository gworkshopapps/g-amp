//! Scrobbling (ListenBrainz, Last.fm) and Discord's "Listening to": what
//! plays is passed on as it plays. Sign-ins are kept in the data folder.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use gamp_core::scrobble::{Scrobbler, Service, Track};
use gamp_core::vault;
use serde::{Deserialize, Serialize};

use crate::playlist::Entry;

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct Accounts {
    pub listenbrainz: Option<(String, String)>,
    pub lastfm: Option<(String, String)>,
    /// A Last.fm sign-in started in the browser, to finish.
    pub lastfm_token: Option<String>,
    pub discord: bool,
}

/// One time through a song.
struct Play {
    key: String,
    /// When it began to play (unix time).
    since: Option<i64>,
    /// Seconds heard, and whether they were enough to pass it on.
    heard: f64,
    counted: bool,
    tick: Instant,
    elapsed: f64,
}

pub struct Social {
    pub accounts: Accounts,
    file: PathBuf,
    scrobbler: Scrobbler,
    presence: Option<gamp_core::discord::Presence>,
    /// The row being listened to: its key, when it began (unix), seconds
    /// heard, whether it was passed on, and the last tick.
    now: Option<Play>,
    track: Track,
    /// A sign-in on its way (they wait on the network).
    pending: Option<mpsc::Receiver<Outcome>>,
    /// What the last sign-in said, for Settings.
    pub status: String,
}

impl Accounts {
    /// Each secret in it, through `f`.
    fn each(mut self, f: impl Fn(&str) -> String) -> Accounts {
        for (secret, _) in [&mut self.listenbrainz, &mut self.lastfm].into_iter().flatten() {
            *secret = f(secret);
        }
        if let Some(t) = &mut self.lastfm_token {
            *t = f(t);
        }
        self
    }
}

/// How a sign-in went.
pub enum Outcome {
    ListenBrainz(anyhow::Result<(String, String)>),
    /// The token, and the page to approve Gamp on.
    LastFmStarted(anyhow::Result<(String, String)>),
    LastFm(anyhow::Result<(String, String)>),
}

impl Social {
    pub fn new(dir: &Path) -> Social {
        // Not accounts.json: the music servers' sign-ins are kept there, and
        // until 0.3.43 these wrote over them (and they over these).
        let file = dir.join("social.json");
        let read = |p: &Path| std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).filter(serde_json::Value::is_object).and_then(|v| serde_json::from_value::<Accounts>(v).ok());
        let kept = gamp_core::store::read_kept::<Accounts>(&file);
        let moved = kept.is_none().then(|| read(&dir.join("accounts.json"))).flatten();
        let moving = moved.is_some();
        let kept = kept.or(moved).unwrap_or_default();
        let accounts = kept.clone().each(|s| vault::open(s.to_owned()));
        // Signed in before there was a vault: saved again, sealed.
        let moving = moving || [&kept.listenbrainz, &kept.lastfm].into_iter().flatten().any(|(s, _)| !vault::is_sealed(s));
        let mut s = Social { accounts, file, scrobbler: Scrobbler::new(dir), presence: None, now: None, track: Track::default(), pending: None, status: String::new() };
        if moving {
            s.save();
        } else {
            s.apply();
        }
        s
    }

    fn apply(&mut self) {
        let mut services = Vec::new();
        // (One the password store won't open now stays out until the next start.)
        let open = |a: &&(String, String)| !vault::is_sealed(&a.0);
        if let Some((token, _)) = self.accounts.listenbrainz.as_ref().filter(open) {
            services.push(Service::ListenBrainz { token: token.clone() });
        }
        if let Some((key, _)) = self.accounts.lastfm.as_ref().filter(open) {
            services.push(Service::LastFm { session_key: key.clone() });
        }
        self.scrobbler.set_services(services);
        let want = self.accounts.discord && gamp_core::discord::available();
        if want && self.presence.is_none() {
            self.presence = Some(gamp_core::discord::Presence::new());
        } else if !want {
            if let Some(p) = self.presence.take() {
                p.clear();
            }
        }
    }

    pub fn save(&mut self) {
        self.apply();
        if let Ok(b) = serde_json::to_vec(&self.accounts.clone().each(vault::seal)) {
            if let Err(e) = gamp_core::store::write_beside(&self.file, &b, true) {
                log::warn!("sign-ins not saved: {e}");
            }
        }
    }

    /// Starts a sign-in in the background (`poll` takes its answer).
    pub fn start(&mut self, job: impl FnOnce() -> Outcome + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(job());
        });
        self.pending = Some(rx);
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// A finished sign-in: saved, and a page to open if there's one.
    pub fn poll(&mut self) -> Option<Option<String>> {
        let outcome = self.pending.as_ref()?.try_recv().ok()?;
        self.pending = None;
        let mut open = None;
        match outcome {
            Outcome::ListenBrainz(Ok((token, user))) => {
                self.status = gamp_ui::lang::tf("ListenBrainz: signed in as {}", &[&user]);
                self.accounts.listenbrainz = Some((token, user));
            }
            Outcome::LastFmStarted(Ok((token, url))) => {
                self.status = gamp_ui::lang::t("Approve Gamp on the Last.fm page, then press Finish sign-in.").to_string();
                self.accounts.lastfm_token = Some(token);
                open = Some(url);
            }
            Outcome::LastFm(Ok((key, user))) => {
                self.status = gamp_ui::lang::tf("Last.fm: signed in as {}", &[&user]);
                self.accounts.lastfm = Some((key, user));
                self.accounts.lastfm_token = None;
            }
            Outcome::ListenBrainz(Err(e)) | Outcome::LastFmStarted(Err(e)) | Outcome::LastFm(Err(e)) => self.status = gamp_ui::lang::t(&e.to_string()).to_string(),
        }
        self.save();
        Some(open)
    }

    /// Every tick: the row that plays, how far in, and whether it's playing.
    pub fn tick(&mut self, e: &Entry, elapsed: f64, duration: Option<f64>, playing: bool) {
        let key = e.key();
        let now = Instant::now();
        // Another song, or this one from its start again after it counted (Repeat, or the next day).
        // Stopped, it begins anew as well.
        let again = |n: &Play| n.counted && elapsed + 5.0 < n.elapsed && elapsed < 5.0 || !playing && elapsed == 0.0 && n.elapsed > 0.0;
        if self.now.as_ref().is_none_or(|n| n.key != key || again(n)) {
            self.track = Track { artist: e.artist.clone(), title: e.title.clone(), album: String::new(), duration };
            self.now = Some(Play { key, since: None, heard: 0.0, counted: false, tick: now, elapsed });
        }
        let Some(n) = self.now.as_mut() else { return };
        self.track.duration = duration.or(self.track.duration);
        // Radio and spoken word aren't scrobbled; a radio title is the station's.
        let counts = !e.live && !e.spoken;
        if playing {
            if n.since.is_none() {
                // When it began to play, not when it was shown: Gamp opens with last time's song.
                n.since = Some(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0));
                n.tick = now;
                if counts {
                    self.scrobbler.now_playing(&self.track);
                }
            }
            // Seconds actually heard (a seek forward doesn't count).
            n.heard += now.duration_since(n.tick).as_secs_f64().min(1.0);
        }
        (n.tick, n.elapsed) = (now, elapsed);
        if let Some(since) = n.since.filter(|_| !n.counted && counts && Scrobbler::rule_met(self.track.duration, n.heard)) {
            n.counted = true;
            self.scrobbler.played(&self.track, since);
        }
        if let Some(p) = &self.presence {
            if playing || elapsed > 0.0 {
                p.set(&e.title, &e.artist, elapsed, duration, playing);
            } else {
                p.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// gamp-core keeps the music servers' sign-ins in accounts.json.
    #[test]
    fn sign_ins_here_leave_the_music_servers_alone() {
        let dir = std::env::temp_dir().join(format!("gamp-social-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let servers = br#"[{"id":"plex-1","kind":"plex","token":"t"}]"#;
        std::fs::write(dir.join("accounts.json"), servers).unwrap();
        let mut s = Social::new(&dir);
        s.accounts.discord = true;
        s.save();
        assert_eq!(std::fs::read(dir.join("accounts.json")).unwrap(), servers);
        assert!(Social::new(&dir).accounts.discord);
        // 0.3.36 to 0.3.42 kept them there: they come along.
        let old = dir.join("old");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("accounts.json"), br#"{"listenbrainz":["tok","ann"]}"#).unwrap();
        assert_eq!(Social::new(&old).accounts.listenbrainz, Some(("tok".into(), "ann".into())));
        std::fs::write(old.join("accounts.json"), servers).unwrap();
        assert_eq!(Social::new(&old).accounts.listenbrainz, Some(("tok".into(), "ann".into())));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_track_is_scrobbled_once_after_enough_listening() {
        let dir = std::env::temp_dir().join(format!("gamp-social-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = Social::new(&dir);
        let e = Entry { path: "/a.mp3".into(), artist: "A".into(), title: "T".into(), duration: Some(60.0), ..Default::default() };
        s.tick(&e, 0.0, Some(60.0), true);
        s.now.as_mut().unwrap().heard = 31.0;
        s.tick(&e, 31.0, Some(60.0), true);
        assert!(s.now.as_ref().unwrap().counted, "half heard: scrobbled");
        let book = Entry { spoken: true, path: "/b.m4b".into(), ..e.clone() };
        s.tick(&book, 0.0, Some(60.0), true);
        s.now.as_mut().unwrap().heard = 50.0;
        s.tick(&book, 50.0, Some(60.0), true);
        assert!(!s.now.as_ref().unwrap().counted, "spoken word isn't scrobbled");
        std::fs::remove_dir_all(&dir).ok();
    }
}
