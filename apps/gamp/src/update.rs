// "They are new every morning: great is thy faithfulness." Lamentations 3:23 (KJV)
//! Staying up to date: Gamp asks GitHub for the latest release when it
//! starts, every few hours while open, and when you choose Check for
//! updates; it says so in the display and installs it on request: the new
//! app replaces this one and starts. When that doesn't work (a failed
//! download, a read-only install, an installer that gave up), Gamp opens
//! the release's download page so you can install it by hand.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use crate::app::App;

const API: &str = "https://api.github.com/repos/gworkshopapps/g-amp/releases/latest";
const RELEASES: &str = "https://github.com/gworkshopapps/g-amp/releases/latest";
/// How often a running Gamp asks again.
pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
/// Left in the data folder while an update installs; the next start reads it.
const ATTEMPT: &str = "update-attempt.json";

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Release {
    pub version: String,
    pub page: String,
    /// The file for this computer, if the release has one.
    pub asset: Option<(String, String)>,
    /// What's new, as plain text.
    #[serde(default)]
    pub notes: String,
    /// Something here can't wait: the update question opens by itself.
    /// Otherwise the "Update Gamp" button is all that shows.
    #[serde(default)]
    pub urgent: bool,
}

/// Whether a release's text calls it urgent for version `ours`: it has the
/// line `<!-- urgent-since: 0.3.43 -->` and `ours` is older than that. Every
/// later release repeats the line. One that can't be read counts as none.
fn urgent(body: &str, ours: &str) -> bool {
    let since = body.split_once("<!-- urgent-since:").and_then(|(_, rest)| rest.split_once("-->")).map(|(v, _)| v.trim());
    since.is_some_and(|v| v.split('.').count() == 3 && v.split('.').all(|p| p.parse::<u64>().is_ok()) && newer(v, ours))
}

/// A release's notes (Markdown) as a few lines of plain text for a dialog.
pub fn plain_notes(md: &str) -> String {
    let mut out = String::new();
    for line in md.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("<!--")) {
        let line = line.trim_start_matches('#').trim().replace("**", "");
        let line = match line.strip_prefix("- ") {
            Some(item) => format!("• {item}"),
            None => line,
        };
        if out.len() + line.len() > 900 {
            out.push_str("…");
            break;
        }
        out.push_str(&line);
        out.push('\n');
    }
    out.trim_end().to_owned()
}

pub enum Msg {
    Checked(Result<Option<Release>, String>, bool),
    Progress(u8),
    Ready(PathBuf, Release),
    Failed(String),
    /// The download isn't signed by Gamp's maker: nothing was installed.
    Refused,
}

/// "0.10.2" > "0.9.9", tolerating a leading "v".
pub fn newer(theirs: &str, ours: &str) -> bool {
    let parse = |v: &str| v.trim_start_matches('v').split(['.', '-']).take(3).map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parse(theirs) > parse(ours)
}

/// Which release file suits this computer.
pub fn pick_asset(names: &[String]) -> Option<usize> {
    let want: &[&str] = if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") { &["macos.dmg", "apple-silicon.dmg", "aarch64.dmg"] } else { &["macos.dmg", "intel.dmg", "x64.dmg"] }
    } else if cfg!(windows) {
        &["setup.exe", ".msi"]
    } else if std::env::var_os("APPIMAGE").is_some() {
        &[".appimage"]
    } else if cfg!(target_arch = "aarch64") {
        &["arm64.deb"]
    } else {
        &["amd64.deb", ".appimage"]
    };
    want.iter().find_map(|w| names.iter().position(|n| n.to_lowercase().ends_with(w)))
}

fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder().user_agent(concat!("Gamp/", env!("CARGO_PKG_VERSION"))).connect_timeout(Duration::from_secs(15)).timeout(None).build().expect("http client")
}

fn check() -> Result<Option<Release>, String> {
    let r: serde_json::Value = client().get(API).timeout(Duration::from_secs(20)).send().map_err(|e| e.to_string())?.json().map_err(|e| e.to_string())?;
    let tag = r["tag_name"].as_str().unwrap_or("").to_owned();
    if tag.is_empty() {
        return Err("no releases yet".into());
    }
    if !newer(&tag, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let assets: Vec<(String, String)> = r["assets"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| Some((x["name"].as_str()?.to_owned(), x["browser_download_url"].as_str()?.to_owned()))).collect())
        .unwrap_or_default();
    let names: Vec<String> = assets.iter().map(|a| a.0.clone()).collect();
    let asset = pick_asset(&names).map(|i| assets[i].clone());
    let body = r["body"].as_str().unwrap_or("");
    Ok(Some(Release { version: tag.trim_start_matches('v').to_owned(), page: r["html_url"].as_str().unwrap_or("").to_owned(), asset, notes: plain_notes(body), urgent: urgent(body, env!("CARGO_PKG_VERSION")) }))
}

/// "Gamp 0.4.0 is out: update now?", with what's new. Later: it stays in the menu.
fn question(r: &Release) -> String {
    use gamp_ui::lang::{t, tf};
    let notes = if r.notes.is_empty() { String::new() } else { format!("\n\n{}\n{}", t("What's new:"), r.notes) };
    tf("Gamp {} is out (you have {}). Update now? Gamp closes, updates and opens again.", &[&r.version, &env!("CARGO_PKG_VERSION")]) + &notes
}

fn download(url: &str, to: &Path, tx: &mpsc::Sender<Msg>) -> Result<(), String> {
    use std::io::{Read, Write};
    let mut res = client().get(url).send().map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("download answered {}", res.status()));
    }
    let total = res.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(to).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 256 * 1024];
    let (mut got, mut last) = (0u64, 0u8);
    loop {
        let n = res.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        if total > 0 {
            let pct = (got * 100 / total) as u8;
            if pct != last {
                last = pct;
                let _ = tx.send(Msg::Progress(pct));
            }
        }
    }
    Ok(())
}

/// A new folder only this user can write in: on Linux the temporary folder
/// is everyone's, and another user could have made one by a name they guess,
/// to swap the download before it runs.
fn private_dir() -> std::io::Result<PathBuf> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("gamp-update-{}-{now}", std::process::id()));
    let mut b = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(&dir).map(|_| dir)
}

/// The scripts that finish an update once Gamp (GAMP_PID) has quit. Paths
/// come in as variables, so a quote or a $ in a folder's name can't break
/// them ("C:\Users\O'Brien").
///
/// Whatever happens, Gamp opens again: the new one, or the old one,
/// which then sees the update didn't take and opens the download page.
const MAC: &str = r#"while kill -0 "$GAMP_PID" 2>/dev/null; do sleep 0.3; done
rm -rf "$GAMP_APP.old"
# Only once the old app is safely aside is anything at its place touched.
if mv "$GAMP_APP" "$GAMP_APP.old"; then
  if cp -R "$GAMP_FILE" "$GAMP_APP"; then rm -rf "$GAMP_APP.old" "$GAMP_FILE"; else rm -rf "$GAMP_APP"; mv "$GAMP_APP.old" "$GAMP_APP"; fi
fi
open "$GAMP_APP""#;

/// What macOS must find in a new Gamp.app: our bundle id, signed with our
/// team's Developer ID, issued by Apple. codesign checks this itself; the
/// team name it can print is only text that any signature may claim.
const OURS: &str = r#"=identifier "co.fillinthe.gamp" and anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = "84BQNM2S7G""#;

fn signed_by_us(app: &Path) -> bool {
    // A link would be checked at its target, which could change afterwards.
    app.symlink_metadata().is_ok_and(|m| m.is_dir())
        && std::process::Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict", "-R", OURS]).arg(app).output().is_ok_and(|o| o.status.success())
}

/// Copies the app out of a downloaded disk image, next to it, and checks
/// that copy: it is the one that gets installed.
fn unpack(dmg: &Path) -> Result<PathBuf, Msg> {
    use std::process::{Command, Stdio};
    let (mount, app) = (dmg.with_extension("mount"), dmg.with_extension("app"));
    let ok = |c: &mut Command| c.stdin(Stdio::null()).status().is_ok_and(|s| s.success());
    if !ok(Command::new("/usr/bin/hdiutil").args(["attach", "-nobrowse", "-readonly", "-quiet", "-mountpoint"]).arg(&mount).arg(dmg)) {
        return Err(Msg::Failed("the disk image doesn't open".into()));
    }
    let copied = ok(Command::new("/usr/bin/ditto").arg(mount.join("Gamp.app")).arg(&app));
    ok(Command::new("/usr/bin/hdiutil").args(["detach", "-quiet"]).arg(&mount));
    if !copied {
        return Err(Msg::Failed("the disk image has no Gamp in it".into()));
    }
    if signed_by_us(&app) {
        return Ok(app);
    }
    let _ = std::fs::remove_dir_all(&app);
    Err(Msg::Refused)
}

/// Waits for Gamp to close, installs silently, starts it again.
const WINDOWS: &str = "$p = Get-Process -Id $env:GAMP_PID -ErrorAction SilentlyContinue; if ($p) { $p.WaitForExit() }; Start-Process -Wait -FilePath $env:GAMP_FILE -ArgumentList '/S'; Start-Process -FilePath $env:GAMP_APP";

const APPIMAGE: &str = r#"while kill -0 "$GAMP_PID" 2>/dev/null; do sleep 0.3; done
chmod +x "$GAMP_FILE" && mv -f "$GAMP_FILE" "$GAMP_APP"; "$GAMP_APP" &"#;

fn finish(mut shell: std::process::Command, file: &Path, app: &Path) -> std::io::Result<std::process::Child> {
    shell.env("GAMP_PID", std::process::id().to_string()).env("GAMP_FILE", file).env("GAMP_APP", app).spawn()
}

fn sh(script: &str) -> std::process::Command {
    let mut c = std::process::Command::new("sh");
    c.arg("-c").arg(script);
    c
}

/// The .app this program runs from (macOS), or None when run loose.
fn this_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app = exe.parent()?.parent()?.parent()?;
    (app.extension()? == "app").then(|| app.to_path_buf())
}

/// What to tell the person after a start: the update `attempt` that was
/// left behind didn't take if this is still an older version.
pub fn failed_attempt(attempt: &Release, ours: &str) -> bool {
    newer(&attempt.version, ours)
}

/// Whether files can be created next to `path` (where the new app goes).
fn can_write_beside(path: &Path) -> bool {
    let Some(dir) = path.parent() else { return false };
    let probe = dir.join(format!(".gamp-update-{}", std::process::id()));
    let ok = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

impl App {
    /// Asks GitHub in the background; `said` reports "up to date" too.
    pub fn update_check(&mut self, said: bool) {
        self.update_checked = std::time::Instant::now();
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Checked(check(), said));
        });
    }

    pub fn update_poll(&mut self) {
        let Some(rx) = &self.update_rx else { return };
        let msgs: Vec<Msg> = rx.try_iter().collect();
        for m in msgs {
            match m {
                Msg::Checked(Ok(Some(r)), said) => {
                    self.main.message = Some(gamp_ui::lang::tmf("GAMP {} IS OUT - RIGHT-CLICK › UPDATE", &[&r.version]));
                    self.message_until = Some(std::time::Instant::now() + Duration::from_secs(8));
                    self.update = Some(r.clone());
                    self.main.update = true;
                    if self.update_now {
                        self.update_install();
                    } else if said || r.urgent {
                        self.ask(crate::dialog::Ask::Update(question(&r)));
                    }
                }
                Msg::Checked(Ok(None), said) => {
                    if self.update_now {
                        println!("Gamp {} is up to date", env!("CARGO_PKG_VERSION"));
                        self.quit = true;
                    }
                    if said {
                        self.say_f("GAMP {} IS UP TO DATE", &[&env!("CARGO_PKG_VERSION")]);
                    }
                }
                Msg::Checked(Err(e), said) => {
                    if said {
                        self.say_f("CAN'T CHECK FOR UPDATES: {}", &[&e]);
                    }
                }
                Msg::Progress(p) => {
                    self.main.message = Some(gamp_ui::lang::tmf("DOWNLOADING UPDATE {}%", &[&p]));
                    self.message_until = Some(std::time::Instant::now() + Duration::from_secs(3));
                }
                Msg::Ready(file, r) => self.update_apply(&file, &r),
                Msg::Failed(e) => self.update_by_hand(&gamp_ui::lang::tmf("UPDATE FAILED ({})", &[&e])),
                // Not the download page: the same file is on it.
                Msg::Refused => self.say("UPDATE NOT INSTALLED: IT ISN'T SIGNED BY GAMP'S MAKER"),
            }
            self.mark(crate::app::Kind::Main);
        }
    }

    /// The automatic update didn't work: open the download page instead.
    fn update_by_hand(&mut self, why: &str) {
        let page = self.update.as_ref().map(|r| r.page.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| RELEASES.into());
        crate::backend::open_in_browser(&page);
        self.say_f("{} - OPENED THE DOWNLOAD PAGE", &[&why]);
    }

    /// At start: did the update we quit for install? If not, say so, open
    /// its download page and return true (no need to ask GitHub again).
    pub fn update_after_restart(&mut self) -> bool {
        let path = self.data_dir.join(ATTEMPT);
        let Some(attempt) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Release>(&b).ok()) else { return false };
        let _ = std::fs::remove_file(&path);
        if !failed_attempt(&attempt, env!("CARGO_PKG_VERSION")) {
            return false;
        }
        self.update = Some(attempt.clone());
        self.main.update = true;
        self.update_by_hand(&gamp_ui::lang::tmf("GAMP {} DIDN'T INSTALL", &[&attempt.version]));
        true
    }

    /// Asks again every few hours while Gamp stays open.
    pub fn update_tick(&mut self) {
        if self.update.is_none() && self.update_checked.elapsed() >= CHECK_EVERY && std::env::var_os("GAMP_NO_UPDATE_CHECK").is_none() {
            self.update_check(false);
        }
    }

    /// Shows a message in the display for a few seconds.
    pub fn say(&mut self, text: &str) {
        self.say_f(text, &[]);
    }

    /// `say` with `{}`s filled in. The display shows it in the language in
    /// use; a problem is kept in English for the report.
    pub fn say_f(&mut self, text: &str, args: &[&dyn std::fmt::Display]) {
        let english = gamp_ui::lang::fill(text, args);
        if english.starts_with("CAN'T") {
            // The wording without what filled it in (titles, names): never the music.
            // Can't play: reported where it happens, with the file's type (see app.rs).
            if text != "CAN'T PLAY: {}" {
                self.problem(text, None);
            }
            self.last_error = Some(english);
        }
        let text = gamp_ui::lang::tmf(text, args);
        self.main.message = Some(text.to_uppercase());
        // Long enough to scroll past once (a letter every 220 ms) when it doesn't fit.
        let secs = (text.chars().count() as u64 * 22 / 100 + 3).max(5);
        self.message_until = Some(std::time::Instant::now() + Duration::from_secs(secs));
        self.mark(crate::app::Kind::Main);
    }

    /// Downloads the new version, then installs it.
    pub fn update_install(&mut self) {
        let Some(r) = self.update.clone() else { return self.update_check(true) };
        let Some((name, url)) = r.asset.clone() else {
            crate::backend::open_in_browser(&r.page);
            return self.say("OPENED THE DOWNLOAD PAGE");
        };
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        self.say("DOWNLOADING UPDATE…");
        std::thread::spawn(move || {
            let got = private_dir().map_err(|e| e.to_string()).and_then(|dir| {
                let file = dir.join(&name);
                download(&url, &file, &tx).map(|_| file)
            });
            let got = got.map_err(Msg::Failed).and_then(|file| {
                if !cfg!(target_os = "macos") {
                    return Ok(file);
                }
                let app = unpack(&file);
                let _ = std::fs::remove_file(&file);
                app
            });
            let _ = tx.send(got.map_or_else(|e| e, |file| Msg::Ready(file, r)));
        });
    }

    /// Hands over to a small script that swaps the app once Gamp has
    /// quit, then starts the new one.
    fn update_apply(&mut self, file: &Path, r: &Release) {
        let result: Result<(), String> = if cfg!(target_os = "macos") {
            match this_bundle() {
                None => Err("run Gamp from its .app to update it".into()),
                // Run from the disk image, or from where macOS keeps apps that
                // weren't moved (App Translocation): nothing can be replaced there.
                Some(app) if !can_write_beside(&app) => Err("Gamp can't replace itself where it is".into()),
                Some(app) => finish(sh(MAC), file, &app).map(|_| ()).map_err(|e| e.to_string()),
            }
        } else if cfg!(windows) {
            let mut shell = std::process::Command::new("powershell");
            shell.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", WINDOWS]);
            std::env::current_exe().and_then(|exe| finish(shell, file, &exe)).map(|_| ()).map_err(|e| e.to_string())
        } else if let Some(image) = std::env::var_os("APPIMAGE").filter(|_| file.extension().is_some_and(|e| e.eq_ignore_ascii_case("appimage"))) {
            finish(sh(APPIMAGE), file, Path::new(&image)).map(|_| ()).map_err(|e| e.to_string())
        } else {
            // A .deb needs the system's installer (and your password).
            crate::backend::open_in_browser(&file.display().to_string());
            self.say_f("OPENED GAMP {} IN YOUR SOFTWARE INSTALLER", &[&r.version]);
            return;
        };
        match result {
            Ok(()) => {
                // The next start checks this to see whether the update took.
                if let Ok(json) = serde_json::to_vec(r) {
                    let _ = std::fs::write(self.data_dir.join(ATTEMPT), json);
                }
                self.save_session();
                self.quit = true;
            }
            Err(e) => self.update_by_hand(&gamp_ui::lang::tmf("UPDATE FAILED ({})", &[&e])),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_files() {
        assert!(newer("v0.3.0", "0.2.0"));
        assert!(newer("0.10.0", "0.9.9"));
        assert!(!newer("v0.2.0", "0.2.0"));
        assert!(!newer("0.1.9", "0.2.0"));
        let names: Vec<String> = ["Gamp-v0.3.0-macOS-apple-silicon.dmg", "Gamp-v0.3.0-macOS-intel.dmg", "Gamp-v0.3.0-Windows-setup.exe", "Gamp-v0.3.0-Linux-arm64.deb", "Gamp-v0.3.0-Linux-amd64.deb", "Gamp-v0.3.0-Linux-x86_64.AppImage"].map(String::from).to_vec();
        let i = pick_asset(&names).unwrap();
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            assert_eq!(names[i], "Gamp-v0.3.0-Linux-amd64.deb");
        }
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            assert_eq!(names[i], "Gamp-v0.3.0-macOS-apple-silicon.dmg");
        }
        let mut both = names.clone();
        both.push("Gamp-0.3.0-macOS.dmg".into());
        if cfg!(target_os = "macos") {
            assert_eq!(both[pick_asset(&both).unwrap()], "Gamp-0.3.0-macOS.dmg");
        }
        if cfg!(windows) {
            assert_eq!(names[i], "Gamp-v0.3.0-Windows-setup.exe");
        }
    }

    #[test]
    fn release_notes_read_as_plain_text() {
        let md = "## SoundCloud\n\n- **See when tracks were posted.** Click a header.\n- Latest from an artist.\n";
        assert_eq!(plain_notes(md), "SoundCloud\n• See when tracks were posted. Click a header.\n• Latest from an artist.");
        assert!(plain_notes(&"- word\n".repeat(500)).ends_with('…'));
    }

    #[test]
    fn only_an_urgent_update_asks_by_itself() {
        let body = "- Fixes.\n\n<!-- urgent-since: 0.3.43 -->\n";
        assert!(urgent(body, "0.3.42") && urgent(body, "0.2.99"));
        assert!(!urgent(body, "0.3.43") && !urgent(body, "0.3.44") && !urgent(body, "0.4.0"));
        for other in ["- Fixes.", "", "<!-- urgent-since: -->", "<!-- urgent-since: soon -->", "<!-- urgent-since: 9.x.1 -->", "<!-- urgent-since: 9.9.9", "urgent-since: 9.9.9"] {
            assert!(!urgent(other, "0.3.42"), "{other}");
        }
        assert_eq!(plain_notes(body), "• Fixes.");
    }

    #[test]
    fn a_start_after_an_update_knows_whether_it_took() {
        let r = Release { version: "0.4.0".into(), page: String::new(), asset: None, notes: String::new(), urgent: false };
        assert!(failed_attempt(&r, "0.3.0"), "still the old version: it didn't take");
        assert!(!failed_attempt(&r, "0.4.0"));
        assert!(!failed_attempt(&r, "0.4.1"));
    }

    #[cfg(unix)]
    #[test]
    fn an_update_lands_in_a_folder_with_an_odd_name() {
        use std::os::unix::fs::PermissionsExt;
        let dir = private_dir().unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        let odd = dir.join("O'Brien \"$HOME\" `x`");
        std::fs::create_dir_all(&odd).unwrap();
        let (file, app) = (odd.join("new.AppImage"), odd.join("Gamp.AppImage"));
        std::fs::write(&file, "#!/bin/sh\necho new > \"$0.ran\"\n").unwrap();
        std::fs::write(&app, "old").unwrap();
        // This test itself is what it would wait for.
        let script = APPIMAGE.replace("kill -0", "false");
        assert!(finish(sh(&script), &file, &app).unwrap().wait().unwrap().success());
        for _ in 0..100 {
            if odd.join("Gamp.AppImage.ran").exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(odd.join("Gamp.AppImage.ran").exists() && !file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Signed by nobody, or by somebody who only says they are us.
    #[cfg(target_os = "macos")]
    #[test]
    fn only_our_signature_will_do() {
        let dir = private_dir().unwrap();
        let app = dir.join("Gamp.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::copy("/bin/echo", app.join("Contents/MacOS/gamp")).unwrap();
        std::fs::write(app.join("Contents/Info.plist"), r#"<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>co.fillinthe.gamp</string><key>CFBundleExecutable</key><string>gamp</string></dict></plist>"#).unwrap();
        assert!(!signed_by_us(&app), "no signature of its own");
        let run = |args: &[&str]| std::process::Command::new("/usr/bin/codesign").args(args).arg(&app).output().unwrap().status.success();
        assert!(run(&["--force", "--sign", "-", "--team-identifier", "84BQNM2S7G"]));
        assert!(run(&["--verify", "--deep", "--strict"]), "a sound signature, so only the maker is wrong");
        assert!(!signed_by_us(&app));
        assert!(!signed_by_us(Path::new("/System/Applications/Calculator.app")), "Apple's, not ours");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_new_app_takes_the_old_ones_place_or_the_old_one_stays() {
        let dir = private_dir().unwrap();
        let (new, app) = (dir.join("new.app"), dir.join("O'Brien $HOME.app"));
        for (d, what) in [(&new, "new"), (&app, "old")] {
            std::fs::create_dir(d).unwrap();
            std::fs::write(d.join("what"), what).unwrap();
        }
        // This test itself is what it would wait for, and nothing is opened.
        let script = MAC.replace("kill -0", "false").replace("open ", "true ");
        let swap = || assert!(finish(sh(&script), &new, &app).unwrap().wait().unwrap().success());
        swap();
        assert_eq!(std::fs::read_to_string(app.join("what")).unwrap(), "new");
        assert!(!new.exists());
        swap(); // nothing to copy this time
        assert_eq!(std::fs::read_to_string(app.join("what")).unwrap(), "new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// GAMP_TEST_DMG=<file> GAMP_TEST_EXPECT=ok|refused, with --ignored.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn a_disk_image_by_hand() {
        let got = match unpack(Path::new(&std::env::var("GAMP_TEST_DMG").unwrap())) {
            Ok(_) => "ok".to_owned(),
            Err(Msg::Refused) => "refused".into(),
            Err(Msg::Failed(e)) => e,
            Err(_) => unreachable!(),
        };
        assert_eq!(got, std::env::var("GAMP_TEST_EXPECT").unwrap());
    }

    #[test]
    fn knows_where_it_can_replace_itself() {
        let dir = std::env::temp_dir().join(format!("gamp-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(can_write_beside(&dir.join("Gamp.app")));
        assert!(!can_write_beside(Path::new("/System/Gamp.app")));
        let _ = std::fs::remove_dir(&dir);
    }
}
