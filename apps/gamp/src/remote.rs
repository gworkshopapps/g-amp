// "Also I heard the voice of the Lord, saying, Whom shall I send, and who will go for us? Then said I, Here am I; send me." Isaiah 6:8 (KJV)
//! Gamp without its windows: `gamp play`, `gamp status --json` and the
//! rest from a command line, and the same jobs for AI assistants through
//! `gamp mcp` (stdio). Both talk to the running Gamp over its local server
//! (127.0.0.1 only); assistants are refused until Options › Let AI
//! assistants control Gamp is on. Nothing here ever hands out sign-ins,
//! tokens or the addresses of network tracks.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use axum::routing::post;
use axum::Json;
use gamp_audio::State;
use gamp_core::store::paths;
use serde_json::{json, Value};
use winit::event_loop::EventLoopProxy;

use crate::app::App;
use crate::backend::UserEvent;
use crate::playlist::{Entry, Listed};

/// The jobs: name, command-line use, what it does, its MCP arguments.
const JOBS: &[(&str, &str, &str, &str)] = &[
    ("status", "status", "What's playing: state, track, position, volume, skin.", "{}"),
    ("play", "play [N]", "Play, or play row N of the playlist (1 is the first).", r#"{"n":{"type":"integer","minimum":1,"description":"Playlist row, 1 is the first"}}"#),
    ("pause", "pause", "Pause (again: carry on).", "{}"),
    ("stop", "stop", "Stop.", "{}"),
    ("next", "next", "Next track.", "{}"),
    ("prev", "prev", "Previous track.", "{}"),
    ("volume", "volume [0-100]", "Set the volume, or say what it is.", r#"{"level":{"type":"number","minimum":0,"maximum":100}}"#),
    ("seek", "seek SECONDS|M:SS", "Go to a place in the current track.", r#"{"seconds":{"type":"number","minimum":0}}"#),
    ("open", "open FILE|FOLDER|URL...", "Play files, folders, playlists or a radio or web address, in place of the playlist.", r#"{"items":{"type":"array","items":{"type":"string"},"description":"Full file or folder paths, or http(s) addresses"}}"#),
    ("add", "add FILE|FOLDER|URL...", "Add files, folders, playlists or addresses to the end of the playlist.", r#"{"items":{"type":"array","items":{"type":"string"}}}"#),
    ("queue", "queue", "The playlist, with the current row marked.", "{}"),
    ("skins", "skins", "The skins you have, and the one in use.", "{}"),
    ("skin", "skin NAME|FILE|default", "Change the skin: one from `skins`, a .wsz file, or `default`.", r#"{"name":{"type":"string"}}"#),
];

const OFF: &str = "AI assistants are off. Turn on Options › Let AI assistants control Gamp in Gamp first.";

const CLOSING: &str = "Gamp is closing.";
const OTHER: &str = "That Gamp belongs to somebody else on this computer.";

fn usage() -> String {
    let mut s = String::from("Gamp from the command line (Gamp must be open).\n\nUsage: gamp <command> [--json]\n\n");
    for (_, u, d, _) in JOBS {
        s += &format!("  {u:<26} {d}\n");
    }
    s += "  mcp                        Serve these to an AI assistant (MCP, stdio).\n\n";
    s += "  --json prints data as JSON. Exit codes: 0 done, 1 Gamp said no, 2 wrong use, 3 Gamp isn't open.\n";
    s
}

// ---- the running app ------------------------------------------------------

impl App {
    /// One job, asked from outside. `mcp`: an AI assistant is asking.
    pub fn remote(&mut self, cmd: &str, a: &Value, mcp: bool) -> Result<Value, String> {
        if mcp && !self.mcp_on {
            return Err(OFF.into());
        }
        match cmd {
            "status" => {}
            // Started again while open: its windows come forward.
            "show" => {
                if let Some(p) = &self.proxy {
                    let _ = p.send_event(UserEvent::Reopen);
                }
            }
            "play" => match a["n"].as_u64() {
                Some(n) if n >= 1 && (n as usize) <= self.playlist.entries.len() => self.play_index(n as usize - 1),
                Some(n) => return Err(format!("There's no row {n}: the playlist has {}.", self.playlist.entries.len())),
                None if self.player.status().state == gamp_audio::State::Playing => {}
                None => self.play(),
            },
            "pause" => self.pause(),
            "stop" => self.stop(),
            "next" => self.step(true),
            "prev" => self.step(false),
            "volume" => {
                if let Some(v) = a["level"].as_f64() {
                    self.set_volume((v / 100.0) as f32, false);
                    self.say_f("VOLUME: {}%", &[&(self.main.volume * 100.0).round()]);
                }
                return Ok(json!({ "volume": (self.main.volume * 100.0).round() }));
            }
            "seek" => self.seek(a["seconds"].as_f64().ok_or("Say where: seconds.")?.max(0.0)),
            "open" | "add" => {
                let items: Vec<String> = a["items"].as_array().map(|v| v.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default();
                if items.is_empty() {
                    return Err("Nothing to open.".into());
                }
                // Windows starts Gamp once for each of several files opened
                // together; each hands its own over, and they belong together.
                let together = a["batch"].as_bool() == Some(true) && self.batch.replace(Instant::now()).is_some_and(|t| t.elapsed() < Duration::from_secs(2));
                let replace = cmd == "open" && !together;
                let (urls, files): (Vec<String>, Vec<String>) = items.into_iter().partition(|s| s.starts_with("http://") || s.starts_with("https://"));
                let came = !files.is_empty() && self.open_files(files.iter().map(|f| paths::path(f)).collect(), replace);
                if !urls.is_empty() {
                    let entries: Vec<Entry> = urls.into_iter().map(|url| Self::listed_entry(Listed::Link { title: url.clone(), url, duration: None })).collect();
                    // Files already took the playlist's place: the links follow them.
                    self.put_entries(entries, replace && !came);
                }
            }
            "queue" => {
                let rows: Vec<Value> = self.playlist.entries.iter().enumerate().map(|(i, e)| row(i, e, i == self.playlist.current)).collect();
                return Ok(json!({ "current": self.playlist.current + 1, "rows": rows }));
            }
            "skins" => {
                let names: Vec<String> = self.skins().iter().filter_map(|p| Some(p.file_stem()?.to_string_lossy().into_owned())).collect();
                return Ok(json!({ "current": self.skin_name(), "skins": names }));
            }
            "skin" => {
                let name = a["name"].as_str().unwrap_or("").trim();
                let low = name.to_lowercase();
                if matches!(low.trim_start_matches("gamp "), "" | "default" | "modern" | "classic") {
                    self.modern = !low.ends_with("classic");
                    self.load_skin(None);
                } else {
                    let mine = self.skins();
                    let pick = mine.iter().find(|p| p.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == low)).or_else(|| mine.iter().find(|p| p.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase().contains(&low))));
                    let path = match pick {
                        Some(p) => p.clone(),
                        None if PathBuf::from(name).is_file() => PathBuf::from(name),
                        None => return Err(format!("No skin called {name}. `gamp skins` lists them.")),
                    };
                    self.load_skin(Some(path));
                }
                return Ok(json!({ "skin": self.skin_name() }));
            }
            _ => return Err(format!("No such command: {cmd}")),
        }
        Ok(self.remote_status())
    }

    fn skin_name(&self) -> String {
        self.skin_path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| if self.modern { "GAMP Modern" } else { "GAMP Classic" }.into())
    }

    fn remote_status(&self) -> Value {
        let st = self.player.status();
        let state = match st.state {
            State::Playing => "playing",
            State::Paused => "paused",
            State::Stopped => "stopped",
        };
        let track = self.playlist.current().map(|e| row(self.playlist.current, e, true));
        let (late, latest) = self.player.late();
        let latest: Vec<Value> = latest.iter().map(|l| json!({ "at": l.at, "wait_ms": l.wait_ms, "lost_ms": l.lost_ms })).collect();
        json!({
            "state": state,
            "track": track,
            "position": (self.main.elapsed * 10.0).round() / 10.0,
            "volume": (self.main.volume * 100.0).round(),
            "shuffle": self.playlist.shuffle,
            "repeat": self.playlist.repeat,
            "rows": self.playlist.entries.len(),
            "skin": self.skin_name(),
            // Moments of silence because no sound was ready in time, since Gamp opened.
            "dropouts": self.player.dropouts(),
            // Times the sound was connected anew or moved to another device.
            "reconnected": self.player.reconnected(),
            // Damaged pieces of a file or stream that were passed over.
            "damaged": gamp_audio::decode::DAMAGED.load(std::sync::atomic::Ordering::Relaxed),
            // Times the system asked for sound late; `lost_ms` over 0 was heard.
            "late": late,
            "late_latest": latest,
        })
    }
}

/// A playlist row as shown outside: never a network track's address.
fn row(i: usize, e: &Entry, current: bool) -> Value {
    // A link without a name goes by its address: only where it's from is shown.
    let title = match e.title.split_once("://") {
        Some((_, rest)) if e.url.is_some() => rest.split(['/', '?', '#']).next().unwrap_or("").rsplit('@').next().unwrap_or(""),
        _ => &e.title,
    };
    let mut v = json!({ "n": i + 1, "title": title, "artist": e.artist, "duration": e.duration, "live": e.live, "current": current });
    if e.url.is_none() {
        v["file"] = json!(e.path.to_string_lossy());
    }
    v
}

/// The first of the files to open that isn't there.
pub(crate) fn missing(cmd: &str, args: &Value) -> Option<String> {
    let items = args["items"].as_array().filter(|_| matches!(cmd, "open" | "add"))?;
    items.iter().filter_map(|s| s.as_str()).filter(|s| !s.starts_with("http://") && !s.starts_with("https://")).find(|f| !paths::path(f).exists()).map(str::to_owned)
}

/// `POST /api/remote {cmd, args, mcp}` on the local server, answered by the
/// window thread.
pub fn route(proxy: Option<EventLoopProxy<UserEvent>>) -> axum::Router {
    axum::Router::new().route(
        "/api/remote",
        post(move |Json(b): Json<Value>| {
            let proxy = proxy.clone();
            async move {
                // Everybody signed in on this computer reaches the port: only the
                // Gamp with the same data folder is the asker's own.
                let real = |s: &str| paths::path(s).canonicalize().unwrap_or_else(|_| paths::path(s));
                // (Or the same person's: some terminals on Linux name another folder.)
                let same_person = b["user"].as_str().is_some_and(|u| Some(u) == person().as_deref());
                if !same_person && b["data"].as_str().is_some_and(|d| real(d) != real(&paths::text(&gamp_core::store::data_dir()))) {
                    return Json(json!({ "other": true, "error": OTHER }));
                }
                let Some(p) = proxy else { return Json(json!({ "error": "Gamp isn't ready." })) };
                // (Looked for here, not by the windows: the drive may sleep.)
                let (cmd, args) = (b["cmd"].as_str().unwrap_or("").to_owned(), b["args"].clone());
                if let Ok(Some(f)) = tokio::task::spawn_blocking(move || missing(&cmd, &args)).await {
                    return Json(json!({ "error": format!("Not found: {f}") }));
                }
                let (tx, rx) = tokio::sync::oneshot::channel();
                let ev = UserEvent::Remote { cmd: b["cmd"].as_str().unwrap_or("").to_owned(), args: b["args"].clone(), mcp: b["mcp"].as_bool().unwrap_or(true), reply: tx };
                if p.send_event(ev).is_err() {
                    return Json(json!({ "error": CLOSING }));
                }
                Json(match tokio::time::timeout(Duration::from_secs(10), rx).await {
                    Ok(Ok(Ok(v))) => json!({ "ok": v }),
                    Ok(Ok(Err(e))) => json!({ "error": e }),
                    _ => json!({ "error": "Gamp didn't answer." }),
                })
            }
        }),
    )
}

// ---- the command line and MCP (another process) ---------------------------

enum Fail {
    NotOpen,
    /// Something else answers there: another program, or somebody else's Gamp.
    Strange,
    No(String),
}

fn call(cmd: &str, args: Value, mcp: bool) -> Result<Value, Fail> {
    let data = crate::app::data_dir();
    match call_at(gamp_core::open_port(&data), &data, cmd, args, mcp) {
        Err(Fail::Strange) => Err(Fail::NotOpen), // ours isn't
        r => r,
    }
}

/// Who is signed in, when Gamp uses the usual folder of this person.
fn person() -> Option<String> {
    let name = || std::env::var("USER").or_else(|_| std::env::var("USERNAME")).ok().filter(|n| !n.is_empty());
    if std::env::var_os("WINAMP_DATA").is_some() { None } else { name() }
}

fn call_at(port: u16, data: &std::path::Path, cmd: &str, args: Value, mcp: bool) -> Result<Value, Fail> {
    let url = format!("http://{}:{port}/api/remote", gamp_core::server::HOST);
    let client = reqwest::blocking::Client::builder().no_proxy().timeout(Duration::from_secs(15)).build().map_err(|e| Fail::No(e.to_string()))?;
    let r: Value = client.post(url).json(&json!({ "cmd": cmd, "args": args, "mcp": mcp, "data": paths::text(data), "user": (data == crate::app::data_dir()).then(person).flatten() })).send().and_then(|r| r.error_for_status()?.json()).map_err(|e| if e.is_connect() { Fail::NotOpen } else { Fail::Strange })?;
    if r["other"] == true {
        return Err(Fail::Strange);
    }
    match (r.get("ok"), r["error"].as_str()) {
        (Some(v), _) => Ok(v.clone()),
        (None, Some(e)) => Err(Fail::No(e.to_owned())),
        (None, None) => Err(Fail::Strange),
    }
}

/// Whether the open Gamp took it. Busy (a big folder to read), or a file that isn't
/// there: it's still open, and a second one would play over it.
fn taken(answer: Result<Value, Fail>) -> Open {
    match answer {
        Err(Fail::No(e)) if e == CLOSING => Open::Nobody,
        Ok(_) | Err(Fail::No(_)) => Open::Took,
        Err(Fail::NotOpen) => Open::Nobody,
        Err(Fail::Strange) => Open::Strange,
    }
}

/// Who is on the port when Gamp starts.
#[derive(Debug, PartialEq)]
pub enum Open {
    /// This person's Gamp, which took the files.
    Took,
    /// Nobody, or it is closing.
    Nobody,
    /// Another program, or somebody else's Gamp.
    Strange,
}

/// Gives `files` to the Gamp that's already open (with none, its windows
/// come forward). False when there isn't one. Two at once would play over
/// each other and save over each other's playlist.
pub fn hand_over(files: &[PathBuf]) -> Open {
    let data = crate::app::data_dir();
    hand_over_from(gamp_core::open_port(&data), gamp_core::port(), &data, files)
}

/// `noted`: where this person's Gamp was the last time; else it is on `usual`,
/// or somebody else is.
pub fn hand_over_from(noted: u16, usual: u16, data: &std::path::Path, files: &[PathBuf]) -> Open {
    match hand_over_at(noted, data, files) {
        Open::Took => Open::Took,
        _ if noted != usual => hand_over_at(usual, data, files),
        other => other,
    }
}

pub fn hand_over_at(port: u16, data: &std::path::Path, files: &[PathBuf]) -> Open {
    // Nobody on the port: no wait for an answer that won't come.
    match std::net::TcpListener::bind((gamp_core::server::HOST, port)) {
        Ok(_) => return Open::Nobody,
        // Windows keeps some for itself (Hyper-V, WSL): nobody is there, and nobody may be.
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => return Open::Strange,
        Err(_) => {}
    }
    // A Gamp's server answers this at once, however busy its windows are.
    let knock = reqwest::blocking::Client::builder().no_proxy().timeout(Duration::from_secs(3)).build();
    match knock.map(|c| c.get(format!("http://{}:{port}/", gamp_core::server::HOST)).send()) {
        Ok(Err(e)) if !e.is_connect() => return Open::Strange,
        _ => {}
    }
    if files.is_empty() {
        return taken(call_at(port, data, "show", json!({}), false));
    }
    let items: Vec<String> = files.iter().map(|f| paths::text(&std::path::absolute(f).unwrap_or_else(|_| f.clone()))).collect();
    taken(call_at(port, data, "open", json!({ "items": items, "batch": true }), false))
}

/// `gamp <command> ...`: runs it and gives the exit code; `None` when the
/// arguments aren't a command (files to open, or no arguments).
pub fn cli(args: &[String]) -> Option<i32> {
    let cmd = args.first()?.as_str();
    let help = matches!(cmd, "help" | "--help" | "-h");
    if !help && cmd != "mcp" && !JOBS.iter().any(|j| j.0 == cmd) {
        return None;
    }
    attach_console();
    if help {
        print!("{}", usage());
        return Some(0);
    }
    if cmd == "mcp" {
        return Some(mcp());
    }
    let json_out = args.iter().any(|a| a == "--json");
    let rest: Vec<&str> = args[1..].iter().map(String::as_str).filter(|a| *a != "--json").collect();
    if rest.iter().any(|a| matches!(*a, "--help" | "-h")) {
        let (_, u, d, _) = JOBS.iter().find(|j| j.0 == cmd)?;
        println!("Usage: gamp {u} [--json]\n\n{d}");
        return Some(0);
    }
    let wrong = |m: &str| {
        eprintln!("gamp {cmd}: {m}");
        Some(2)
    };
    let a = match cmd {
        "play" => match rest.first() {
            Some(n) => match n.parse::<u64>() {
                Ok(n) => json!({ "n": n }),
                Err(_) => return wrong("N is a playlist row number."),
            },
            None => json!({}),
        },
        "volume" => match rest.first() {
            Some(v) => match v.trim_end_matches('%').parse::<f64>() {
                Ok(v) if (0.0..=100.0).contains(&v) => json!({ "level": v }),
                _ => return wrong("the volume is 0 to 100."),
            },
            None => json!({}),
        },
        "seek" => match rest.first().and_then(|t| seconds(t)) {
            Some(s) => json!({ "seconds": s }),
            None => return wrong("say where, in seconds or M:SS."),
        },
        "open" | "add" => {
            if rest.is_empty() {
                return wrong("say what to open.");
            }
            // Paths are the shell's: make them whole for the app.
            let items: Vec<String> = rest.iter().map(|s| if s.contains("://") { s.to_string() } else { std::path::absolute(s).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| s.to_string()) }).collect();
            json!({ "items": items })
        }
        "skin" => {
            // A file's place is the shell's, a skin's name isn't one.
            let name = rest.join(" ");
            let file = std::path::absolute(&name).ok().filter(|p| p.is_file());
            json!({ "name": file.map_or(name, |p| p.to_string_lossy().into_owned()) })
        }
        _ => json!({}),
    };
    match call(cmd, a.clone(), false) {
        Ok(v) => {
            if json_out {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            } else {
                print_plain(cmd, &v);
            }
            Some(0)
        }
        Err(Fail::No(e)) => {
            eprintln!("gamp {cmd}: {e}");
            Some(1)
        }
        // Not open: `open` with files starts Gamp with them.
        Err(Fail::NotOpen) if cmd == "open" && a["items"].as_array().is_some_and(|i| i.iter().all(|s| !s.as_str().unwrap_or("").contains("://"))) => {
            let files: Vec<&str> = a["items"].as_array().unwrap().iter().filter_map(|s| s.as_str()).collect();
            match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(files).spawn()) {
                Ok(_) => Some(0),
                Err(e) => {
                    eprintln!("gamp open: couldn't start Gamp: {e}");
                    Some(1)
                }
            }
        }
        Err(Fail::NotOpen | Fail::Strange) => {
            eprintln!("Gamp isn't open. Start Gamp, then try again.");
            Some(3)
        }
    }
}

/// "90", "1:30" or "1:02:03" in seconds.
fn seconds(t: &str) -> Option<f64> {
    t.split(':').try_fold(0.0, |acc, p| Some(acc * 60.0 + p.parse::<f64>().ok().filter(|x| *x >= 0.0)?))
}

fn clock(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn name(t: &Value) -> String {
    let (a, ti) = (t["artist"].as_str().unwrap_or(""), t["title"].as_str().unwrap_or(""));
    if a.is_empty() { ti.to_owned() } else { format!("{a} - {ti}") }
}

fn print_plain(cmd: &str, v: &Value) {
    match cmd {
        "queue" => {
            for r in v["rows"].as_array().into_iter().flatten() {
                let mark = if r["current"].as_bool() == Some(true) { ">" } else { " " };
                let len = r["duration"].as_f64().map(clock).unwrap_or_default();
                println!("{mark}{:>4}. {}  {len}", r["n"], name(r));
            }
        }
        "skins" => {
            let cur = v["current"].as_str().unwrap_or("");
            for own in ["GAMP Modern", "GAMP Classic"] {
                println!("{}{own}", if cur == own { "> " } else { "  " });
            }
            for s in v["skins"].as_array().into_iter().flatten().filter_map(|s| s.as_str()) {
                println!("{}{s}", if s == cur { "> " } else { "  " });
            }
        }
        "volume" => println!("{}%", v["volume"].as_f64().unwrap_or(0.0)),
        "skin" => println!("{}", v["skin"].as_str().unwrap_or("")),
        "status" => {
            let t = &v["track"];
            let what = if t.is_null() { "nothing in the playlist".to_owned() } else { name(t) };
            let len = t["duration"].as_f64().map(|d| format!(" / {}", clock(d))).unwrap_or_default();
            println!("{}: {what}  {}{len}  volume {}%", v["state"].as_str().unwrap_or(""), clock(v["position"].as_f64().unwrap_or(0.0)), v["volume"].as_f64().unwrap_or(0.0));
        }
        _ => {}
    }
}

/// `gamp mcp`: a Model Context Protocol server on stdin/stdout (one JSON-RPC
/// message per line), with the jobs above as tools.
fn mcp() -> i32 {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        eprintln!("gamp mcp is for AI assistants: add it to one as a stdio MCP server. Turn on Options › Let AI assistants control Gamp in Gamp too.");
    }
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = m.get("id").cloned() else { continue }; // a notification
        let reply = match m["method"].as_str().unwrap_or("") {
            "initialize" => Ok(json!({
                "protocolVersion": m["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "gamp", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Controls the Gamp music player on this computer: what's playing, play and pause, tracks, volume, the playlist and skins. Gamp must be open, with Options › Let AI assistants control Gamp turned on."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": JOBS.iter().map(|(n, _, d, props)| json!({
                "name": n,
                "description": d,
                "inputSchema": { "type": "object", "properties": serde_json::from_str::<Value>(props).unwrap_or(json!({})) },
            })).collect::<Vec<_>>() })),
            "tools/call" => {
                let name = m["params"]["name"].as_str().unwrap_or("");
                let args = m["params"]["arguments"].clone();
                let (text, error) = if !JOBS.iter().any(|j| j.0 == name) {
                    (format!("No such tool: {name}"), true)
                } else {
                    match call(name, if args.is_null() { json!({}) } else { args }, true) {
                        Ok(v) => (serde_json::to_string_pretty(&v).unwrap_or_default(), false),
                        Err(Fail::No(e)) => (e, true),
                        Err(Fail::NotOpen | Fail::Strange) => ("Gamp isn't open. Ask the person to start it.".into(), true),
                    }
                };
                Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": error }))
            }
            other => Err(json!({ "code": -32601, "message": format!("Unknown method: {other}") })),
        };
        let msg = match reply {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
        };
        if writeln!(out, "{msg}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
    0
}

/// Windows: Gamp is a windowed program, so a command line it was started
/// from only shows its output once it joins that console.
fn attach_console() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(pid: u32) -> i32;
        }
        unsafe {
            AttachConsole(u32::MAX);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second Gamp opens only when no Gamp is there: not when the open one is busy.
    #[test]
    fn a_busy_gamp_is_still_an_open_one() {
        let no = |e: &str| Err(Fail::No(e.into()));
        for a in [Ok(json!({})), no("Gamp didn't answer."), no("Not found: /x.mp3")] {
            assert_eq!(taken(a), Open::Took);
        }
        assert_eq!([taken(no(CLOSING)), taken(Err(Fail::NotOpen)), taken(Err(Fail::Strange))], [Open::Nobody, Open::Nobody, Open::Strange]);
    }

    #[test]
    fn places_read_as_seconds() {
        assert_eq!(seconds("90"), Some(90.0));
        assert_eq!(seconds("1:30"), Some(90.0));
        assert_eq!(seconds("1:02:03"), Some(3723.0));
        assert_eq!(seconds("x"), None);
    }

    #[test]
    fn every_job_has_a_schema() {
        for (n, _, _, props) in JOBS {
            assert!(serde_json::from_str::<Value>(props).is_ok_and(|v| v.is_object()), "{n}");
        }
    }
}
