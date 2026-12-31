// "Prove all things; hold fast that which is good." 1 Thessalonians 5:21 (KJV)
//! `gamp --selftest`: runs the real app without windows and checks that it
//! plays: a file straight through the engine, and a folder through the
//! library, the local server and the HTTP reader. For CI on every OS.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gamp_audio::OutputKind;
use gamp_ui::library_window::Hot;
use gamp_ui::main_window::PlayState;
use serde_json::json;
use winit::keyboard::{Key, NamedKey};

use crate::app::{App, Kind};
use crate::backend::Backend;

/// A 3-second mono tone as a WAV file.
pub fn tone(path: &std::path::Path) {
    let rate = 22050u32;
    let frames = rate * 3;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + frames * 2).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    for v in [16u32.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), rate.to_le_bytes().to_vec(), (rate * 2).to_le_bytes().to_vec(), 2u16.to_le_bytes().to_vec(), 16u16.to_le_bytes().to_vec()] {
        b.extend_from_slice(&v);
    }
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(frames * 2).to_le_bytes());
    for i in 0..frames {
        b.extend_from_slice(&(((i as f32 * 0.05).sin() * 8000.0) as i16).to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

fn wait(app: &mut App, secs: u64, what: &str, mut done: impl FnMut(&App) -> bool) -> anyhow::Result<()> {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        app.tick();
        if done(app) {
            println!("ok: {what} ({:.1}s)", (Instant::now() + Duration::from_secs(secs) - end).as_secs_f32());
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    anyhow::bail!("timed out: {what} (state {:?}, status {:?})", app.main.state, app.lib.view.status)
}

/// Clicks what the library shows as `id`, where it shows it: scrolled to, pressed, let go.
fn click(app: &mut App, id: &str) -> anyhow::Result<()> {
    for scroll in 0..80 {
        app.redraw(Kind::Library);
        let at = app.lib.hots.iter().find(|(h, _)| matches!(h, Hot::Form(i) | Hot::Button(i) if i == id)).map(|(_, r)| (r.0 + r.2 / 2, r.1 + r.3 / 2));
        if let Some(at) = at {
            app.win_mut(Kind::Library).expect("a library").cursor = at;
            app.press(Kind::Library, None);
            app.release(Kind::Library, None);
            app.tick();
            return Ok(());
        }
        if scroll == 0 {
            app.lib.view.form_scroll = 0;
        }
        app.lib_wheel(-1.0);
    }
    anyhow::bail!("nothing to click called {id}")
}

/// Types into the field `id`, after what's there is taken out.
fn fill(app: &mut App, id: &str, text: &str) -> anyhow::Result<()> {
    click(app, id)?;
    app.key(Kind::Library, &Key::Named(NamedKey::End), None);
    for _ in 0..60 {
        app.key(Kind::Library, &Key::Named(NamedKey::Backspace), None);
    }
    for c in text.chars() {
        app.key(Kind::Library, &Key::Character(c.to_string().into()), Some(&c.to_string()));
    }
    Ok(())
}

/// A WebDAV server that takes one password; what it was offered is counted.
fn webdav(offered: Arc<Mutex<Vec<bool>>>) -> anyhow::Result<u16> {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = l.local_addr()?.port();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let offered = offered.clone();
            std::thread::spawn(move || {
                let mut c = c;
                let (mut req, mut buf) = (Vec::new(), [0u8; 2048]);
                let _ = c.set_read_timeout(Some(Duration::from_millis(400)));
                while let Ok(n) = c.read(&mut buf) {
                    req.extend_from_slice(&buf[..n]);
                    if n == 0 || req.ends_with(b"propfind>") || !req.starts_with(b"PROPFIND") {
                        break;
                    }
                }
                let req = String::from_utf8_lossy(&req).to_lowercase();
                let ok = req.contains("basic yw5uonjpz2h0"); // ann:right
                if req.contains("authorization:") {
                    offered.lock().unwrap().push(ok);
                }
                let body = if ok { r#"<d:multistatus xmlns:d="DAV:"></d:multistatus>"# } else { "" };
                let _ = write!(c, "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", if ok { "207 Multi-Status" } else { "401 Unauthorized" }, body.len());
            });
        }
    });
    Ok(port)
}

/// What a person does most, through the buttons and fields themselves.
fn everyday(app: &mut App, root: &std::path::Path) -> anyhow::Result<()> {
    use crate::library::Page;
    let folders = |a: &App| a.lib.config["folders"].as_array().map_or(0, Vec::len);
    let said = |a: &App, part: &str| a.lib.view.form.iter().flatten().any(|w| matches!(w, gamp_ui::library_window::W::Text(t) if t.contains(part)));
    let servers = |a: &App| a.lib.sources.iter().filter(|s| s.id.starts_with("webdav-")).count();

    // Settings: a folder that isn't there.
    app.lib_open(Page::Settings, true);
    let before = folders(app);
    fill(app, "folder_path", "/no/such/folder")?;
    click(app, "folder:path")?;
    wait(app, 10, "a folder that isn't there is refused, in words", |a| said(a, "There is no folder"))?;
    anyhow::ensure!(folders(app) == before && app.lib.fields["folder_path"].value == "/no/such/folder", "the folders changed");

    // A server: the wrong password, then the right one, and nothing typed twice.
    let offered = Arc::new(Mutex::new(Vec::new()));
    let port = webdav(offered.clone())?;
    for _ in 0..3 {
        click(app, "srv:kind")?;
    }
    fill(app, "srv_url", &format!("127.0.0.1:{port}"))?;
    fill(app, "srv_user", "ann")?;
    fill(app, "srv_pass", "wrong")?;
    click(app, "srv:add")?;
    wait(app, 20, "a wrong password is said", |a| said(a, "wrong user name or password"))?;
    anyhow::ensure!(servers(app) == 0 && *offered.lock().unwrap() == [false], "it went out {:?}", offered.lock().unwrap());
    fill(app, "srv_pass", "right")?;
    app.key(Kind::Library, &Key::Named(NamedKey::Enter), None);
    wait(app, 20, "the right one signs in", |a| servers(a) == 1)?;
    anyhow::ensure!(app.lib.fields["srv_url"].value.is_empty(), "the form is still full");
    let id = app.lib.sources.iter().find(|s| s.id.starts_with("webdav-")).unwrap().id.clone();
    click(app, &format!("srv:rm:{id}"))?;
    wait(app, 5, "Remove asks first", |a| said_button(a, "Really remove?") && servers(a) == 1)?;
    click(app, &format!("srv:rm:{id}"))?;
    wait(app, 10, "and then removes it", |a| servers(a) == 0)?;

    // A playlist: saved, cleared, opened again; and cleared by mistake.
    let music = root.join("Music");
    for i in 0..3 {
        tone(&music.join(format!("Song {i}.wav")));
    }
    app.open_files(vec![music.clone()], true);
    wait(app, 10, "a folder in the playlist", |a| a.playlist.entries.len() == 4)?;
    let list = root.join("mine.m3u8");
    app.answered(crate::dialog::Answer { ask: crate::dialog::Ask::SavePlaylist, paths: vec![list.clone()], yes: false });
    app.menu_action("pl:clear", None);
    anyhow::ensure!(app.playlist.entries.is_empty(), "not cleared");
    app.menu_action("pl:undo", None);
    anyhow::ensure!(app.playlist.entries.len() == 4, "undo: {} rows", app.playlist.entries.len());
    app.menu_action("pl:clear", None);
    app.open_files(vec![list], true);
    wait(app, 10, "a saved playlist opens again", |a| a.playlist.entries.len() == 4 && a.main.state == PlayState::Playing)?;

    // Skins: a good one, a broken one, and Gamp's own.
    let (good, bad) = (root.join("good.wsz"), root.join("bad.wsz"));
    std::fs::write(&good, gamp_skin::DEFAULT_SKIN)?;
    std::fs::write(&bad, b"PK\x03\x04 not a skin")?;
    app.open_files(vec![good], true);
    anyhow::ensure!(app.skin_path.is_some() && app.playlist.entries.len() == 4, "a skin must not touch the playlist");
    let had = app.skin_path.clone();
    app.open_files(vec![bad], true);
    anyhow::ensure!(app.skin_path == had && app.main.message.is_some(), "a broken skin is said, the old one stays");
    app.menu_action("skin:modern", None);
    anyhow::ensure!(app.skin_path.is_none(), "back to Gamp's own");
    println!("ok: skins, a good one and a broken one");

    // Closed and opened again: everything is there.
    app.play_index(2);
    app.save_session();
    let backend = app.backend.take();
    *app = App::new(OutputKind::Null, backend)?;
    app.load_session();
    anyhow::ensure!(app.playlist.entries.len() == 4 && app.playlist.current == 2, "{} rows, at {}", app.playlist.entries.len(), app.playlist.current);
    println!("ok: closed and opened again, the list is there");
    app.player.stop();
    app.lib_start();
    wait(app, 10, "settings again", |a| a.lib.config.is_object())?;
    Ok(())
}

fn said_button(a: &App, label: &str) -> bool {
    a.lib.view.form.iter().flatten().any(|w| matches!(w, gamp_ui::library_window::W::Item { button, .. } if button == label))
}

pub fn run() -> anyhow::Result<()> {
    let root = std::env::temp_dir().join(format!("gamp-selftest-{}", std::process::id()));
    let music = root.join("Music");
    std::fs::create_dir_all(&music)?;
    tone(&music.join("Selftest Tone.wav"));
    // A folder of its own: the person's playlist, settings and skins stay as they are.
    // SAFETY: before any other thread reads the environment.
    unsafe { std::env::set_var("WINAMP_DATA", root.join("data")) };
    if std::env::var_os("WINAMP_PORT").is_none() {
        // SAFETY: before any other thread reads the environment.
        unsafe { std::env::set_var("WINAMP_PORT", "8797") };
    }
    let backend = Backend::start(root.join("data"), None)?;
    println!("ok: local server on port {}", backend.port);
    let mut app = App::new(OutputKind::Null, Some(backend))?;

    app.open_files(vec![music.join("Selftest Tone.wav")], true);
    wait(&mut app, 10, "a file plays", |a| a.main.state == PlayState::Playing && a.main.elapsed > 0.3)?;
    app.player.stop();

    app.lib_start();
    let b = app.backend.as_ref().unwrap();
    b.post("/api/config", json!({ "folders": [music.to_string_lossy()] }), true);
    wait(&mut app, 10, "settings saved", |a| a.lib.config["folders"].as_array().is_some_and(|f| !f.is_empty()))?;
    app.backend.as_ref().unwrap().rescan();
    wait(&mut app, 20, "folder scanned", |a| a.lib.scan.as_ref().is_some_and(|s| !s.scanning && s.found == 1))?;
    app.lib_open(crate::library::Page::List { sid: "local".into(), node: "audio".into(), title: "Local".into() }, true);
    wait(&mut app, 10, "library lists the track", |a| !a.lib.items.is_empty())?;
    app.lib_send(app.lib.items.clone(), false);
    wait(&mut app, 10, "it plays through the local server", |a| a.main.state == PlayState::Playing && a.main.elapsed > 0.3)?;
    app.player.seek(2.0);
    wait(&mut app, 5, "seeking over HTTP", |a| a.main.elapsed >= 2.0)?;

    everyday(&mut app, &root)?;

    // Online, when asked: a pasted SoundCloud link plays and seeks.
    if let Ok(link) = std::env::var("GAMP_SELFTEST_LINK") {
        app.player.stop();
        app.lib_open(crate::library::Page::Search { sid: "soundcloud".into(), title: "SoundCloud › Search".into() }, true);
        app.lib.view.search.value = link;
        app.lib_submit("search");
        wait(&mut app, 30, "a status while it connects", |a| a.main.message.as_ref().is_some_and(|m| m.starts_with("CONNECTING")))?;
        let soundcloud = |a: &App| a.playlist.current().is_some_and(|e| e.url.as_deref().is_some_and(|u| u.contains("/soundcloud/")));
        wait(&mut app, 120, "a SoundCloud link plays", |a| soundcloud(a) && a.main.state == PlayState::Playing && a.main.elapsed > 1.0 && a.main.message.is_none())?;
        // GAMP_SELFTEST_AT=<seconds>: how far in (a long mix, far).
        let at: f64 = std::env::var("GAMP_SELFTEST_AT").ok().and_then(|v| v.parse().ok()).unwrap_or(120.0);
        app.seek(at);
        wait(&mut app, 90, "seeking in a SoundCloud stream", |a| soundcloud(a) && a.main.elapsed >= at)?;
        // Closed and opened again: there, paused, and Play goes on.
        app.save_session();
        let backend = app.backend.take();
        drop(app);
        app = App::new(OutputKind::Null, backend)?;
        app.load_session();
        // Saved (or quit) before the slow seek lands: still the same place.
        app.save_session();
        let s: crate::session::Session = serde_json::from_slice(&std::fs::read(app.data_dir.join("session.json"))?)?;
        anyhow::ensure!((s.position - at).abs() < 3.0, "saved {} while seeking to {at}", s.position);
        println!("ok: the place is kept while it seeks there");
        wait(&mut app, 90, "it opens paused where it was", |a| soundcloud(a) && a.main.state == PlayState::Paused && (a.main.elapsed - at).abs() < 3.0)?;
        app.player.play();
        wait(&mut app, 60, "Play goes on from there", |a| a.main.state == PlayState::Playing && a.main.elapsed > at + 1.0 && a.main.elapsed < at + 20.0)?;
    }

    // Every window draws.
    for k in [crate::app::Kind::Main, crate::app::Kind::Eq, crate::app::Kind::Playlist, crate::app::Kind::Library, crate::app::Kind::Vis] {
        app.redraw(k);
    }
    println!("ok: every window draws");
    fits(&mut app)?;
    let _ = std::fs::remove_dir_all(&root);
    println!("selftest passed");
    Ok(())
}

/// Nothing is cut off, in any language: the library as narrow as it goes, all
/// of Settings, and the button rows the pages have.
fn fits(app: &mut App) -> anyhow::Result<()> {
    use gamp_ui::library_window::{MIN_HEIGHT, MIN_WIDTH};
    let (was, size) = (app.lang.clone(), app.lib.view.size());
    let mut cut = std::collections::BTreeSet::new();
    gamp_ui::font::watch_cuts();
    for (code, _) in gamp_ui::lang::LANGS {
        app.set_lang(Some((*code).into()));
        for kind in 0..6 {
            // (So tall that all of Settings shows at once.)
            (app.lib.view.width, app.lib.view.height, app.lib.kind) = (MIN_WIDTH, 6000, kind);
            app.lib_form();
            app.redraw(Kind::Library);
            cut.extend(gamp_ui::font::take_cuts().into_iter().map(|t| format!("{code} settings: {t}")));
            cut.extend(app.lib.hots.iter().filter(|(h, r)| matches!(h, Hot::Form(_)) && r.0 + r.2 > MIN_WIDTH as i32 - 10).map(|(h, _)| format!("{code} settings, over the edge: {h:?}")));
        }
        app.lib.view.form = None;
        app.lib.view.height = MIN_HEIGHT;
        let row = |l: &[&str]| l.iter().map(|b| (b.to_string(), b.to_string())).collect::<Vec<_>>();
        for buttons in [row(&["Play", "Enqueue", "Play all", "Subscribe", "Add to Favorites"]), row(&["Play", "Enqueue", "Play all", "Unsubscribe", "Remove"]), row(&["Use skin", "Surprise me", "Original skin"])] {
            app.lib.view.buttons = buttons.clone();
            app.redraw(Kind::Library);
            let (w, h) = (MIN_WIDTH as i32, MIN_HEIGHT as i32);
            for (id, _) in &buttons {
                let r = app.lib.hots.iter().find(|(h, _)| *h == Hot::Button(id.clone())).map(|(_, r)| *r);
                if r.is_none_or(|r| r.0 + r.2 > w - 8 || r.1 + r.3 > h - 14) {
                    cut.insert(format!("{code} button outside: {id}"));
                }
            }
            cut.extend(gamp_ui::font::take_cuts().into_iter().map(|t| format!("{code} library: {t}")));
        }
    }
    app.set_lang(was);
    (app.lib.view.width, app.lib.view.height) = size;
    anyhow::ensure!(cut.is_empty(), "cut off:\n{}", cut.into_iter().collect::<Vec<_>>().join("\n"));
    println!("ok: nothing is cut off, in {} languages", gamp_ui::lang::LANGS.len());
    Ok(())
}
