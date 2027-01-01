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
    /// Its SHA-256, as GitHub lists it. Without one it isn't installed.
    #[serde(default)]
    pub sha256: String,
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
        let line = line.trim_start_matches('#').trim().replace("**", "").replace('`', "");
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
    /// Linux: no program here opens a .deb.
    NoInstaller,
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
    } else if this_appimage().is_some() {
        &[".appimage"]
    } else if cfg!(target_arch = "aarch64") {
        &["arm64.deb"]
    } else {
        &["amd64.deb", ".appimage"]
    };
    want.iter().find_map(|w| names.iter().position(|n| n.to_lowercase().ends_with(w)))
}

/// `quiet`: how long an answer, or the next piece of one, may take. (Set here it is
/// for each; set on a request it is for the whole download.)
fn client(quiet: Duration) -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder().user_agent(concat!("Gamp/", env!("CARGO_PKG_VERSION"))).connect_timeout(Duration::from_secs(15)).timeout(quiet).build().expect("http client")
}

fn check() -> Result<Option<Release>, String> {
    let r: serde_json::Value = client(Duration::from_secs(20)).get(API).send().map_err(|e| e.to_string())?.json().map_err(|e| e.to_string())?;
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
    let sha256 = asset.as_ref().and_then(|(name, _)| r["assets"].as_array()?.iter().find(|x| x["name"] == name.as_str())?["digest"].as_str()?.strip_prefix("sha256:")).unwrap_or("").to_owned();
    let body = r["body"].as_str().unwrap_or("");
    Ok(Some(Release { version: tag.trim_start_matches('v').to_owned(), page: r["html_url"].as_str().unwrap_or("").to_owned(), asset, sha256, notes: plain_notes(body), urgent: urgent(body, env!("CARGO_PKG_VERSION")) }))
}

/// "Gamp 0.4.0 is out: update now?", with what's new. Later: it stays in the menu.
fn question(r: &Release) -> String {
    use gamp_ui::lang::{t, tf};
    let notes = if r.notes.is_empty() { String::new() } else { format!("\n\n{}\n{}", t("What's new:"), r.notes) };
    tf("Gamp {} is out (you have {}). Update now? Gamp closes, updates and opens again.", &[&r.version, &env!("CARGO_PKG_VERSION")]) + &notes
}

/// GitHub gives about one connection in three some 30 KB/s for its whole life,
/// and the next one thousands: below this over `WATCH`, another is tried.
const CRAWL: u64 = 100 * 1024;
const WATCH: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
/// So many times; after that it's this computer's line that is slow, and it goes on.
const SWAPS: u32 = 6;

/// Fetches `url`, going on from the same place when a connection breaks, says
/// nothing or crawls. The file is kept only if it is the one the release lists.
fn download(url: &str, sha256: &str, to: &Path, tx: &mpsc::Sender<Msg>) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    let mut file = std::fs::File::create(to).map_err(|e| e.to_string())?;
    let mut sum = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let (mut got, mut total, mut last) = (0u64, None, None);
    let (mut swaps, mut fails) = (0, 0);
    while total.is_none_or(|t| got < t) {
        // How it went wrong, if it did; the connection's end is found by `total`.
        let mut why = String::from("the connection broke off");
        // A client of its own, or it could ask again over the same slow connection.
        let res = client(WATCH * 3).get(url).header("Range", format!("bytes={got}-")).send();
        let before = got;
        match res {
            Err(e) => why = e.to_string(),
            Ok(r) if !r.status().is_success() => why = format!("download answered {}", r.status()),
            Ok(mut res) => {
                if res.status() != reqwest::StatusCode::PARTIAL_CONTENT && got > 0 {
                    // It only sends the whole file: from the start again.
                    use std::io::Seek;
                    file.rewind().and_then(|_| file.set_len(0)).map_err(|e| e.to_string())?;
                    (got, sum) = (0, Sha256::new());
                }
                total = total.or(res.content_length().map(|n| n + got));
                let (mut since, mut mark) = (std::time::Instant::now(), got);
                loop {
                    match res.read(&mut buf) {
                        Ok(0) => {
                            // No length was given: this is all of it.
                            total = total.or(Some(got));
                            break;
                        }
                        Ok(n) => {
                            file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                            sum.update(&buf[..n]);
                            got += n as u64;
                        }
                        Err(e) => {
                            why = e.to_string();
                            break;
                        }
                    }
                    let pct = total.filter(|t| *t > 0).map_or(0, |t| (got.min(t) * 100 / t) as u8);
                    if last != Some(pct) {
                        last = Some(pct);
                        let _ = tx.send(Msg::Progress(pct));
                    }
                    if since.elapsed() >= WATCH {
                        if swaps < SWAPS && ((got - mark) as f64) < CRAWL as f64 * since.elapsed().as_secs_f64() {
                            log::info!("update: a slow connection, trying another at {got} bytes");
                            swaps += 1;
                            break;
                        }
                        (since, mark) = (std::time::Instant::now(), got);
                    }
                }
            }
        }
        if got > before {
            fails = 0;
        } else if total != Some(got) {
            fails += 1;
            if fails >= 5 {
                return Err(why);
            }
            std::thread::sleep(WATCH / 5 * fails);
        }
    }
    file.sync_all().map_err(|e| e.to_string())?;
    if hex(&sum.finalize()) != sha256.to_lowercase() {
        return Err("the download is damaged".into());
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A new folder only this user can write in: on Linux the temporary folder
/// is everyone's, and another user could have made one by a name they guess,
/// to swap the download before it runs.
fn private_dir() -> std::io::Result<PathBuf> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("gamp-update-{}-{now}", std::process::id()));
    #[cfg_attr(windows, allow(unused_mut))]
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
rm -rf "$GAMP_APP.old" "$GAMP_APP.new"
# Copied whole beside the old one first, which takes a while: cut short, Gamp is as it was.
if cp -R "$GAMP_FILE" "$GAMP_APP.new" && mv "$GAMP_APP" "$GAMP_APP.old"; then
  if mv "$GAMP_APP.new" "$GAMP_APP"; then rm -rf "$GAMP_APP.old" "$GAMP_FILE"; else mv "$GAMP_APP.old" "$GAMP_APP"; fi
fi
rm -rf "$GAMP_APP.new"
rmdir "$(dirname "$GAMP_FILE")"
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

/// Windows' word on an installer: signed, unchanged since, trusted, and by us.
const WINDOWS_SIGNED: &str = "$s = Get-AuthenticodeSignature -LiteralPath $env:GAMP_FILE; if ($s.Status -eq 'Valid' -and $s.SignerCertificate.GetNameInfo('SimpleName', $false) -ceq 'Fill in the Blank, LLC') { exit 0 }; exit 1";

fn installer_signed_by_us(file: &Path) -> bool {
    windows_shell(WINDOWS_SIGNED).env("GAMP_FILE", file).status().is_ok_and(|s| s.success())
}

/// PowerShell without a window. (Another PowerShell that started Gamp hands
/// on its own modules' folders, which this one can't load.)
fn windows_shell(script: &str) -> std::process::Command {
    let mut c = std::process::Command::new("powershell");
    c.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", script]).env_remove("PSModulePath");
    // No console window, which "Hidden" alone still flashes up.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    c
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
    // Forced (it is read-only and ours): macOS may refuse while a simulator shuts down.
    ok(Command::new("/usr/bin/hdiutil").args(["detach", "-force", "-quiet"]).arg(&mount));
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
const WINDOWS: &str = "$p = Get-Process -Id $env:GAMP_PID -ErrorAction SilentlyContinue; if ($p) { $p.WaitForExit() }; Start-Process -Wait -FilePath $env:GAMP_FILE -ArgumentList '/S'; Start-Process -FilePath $env:GAMP_APP; Remove-Item -LiteralPath $env:GAMP_FILE; Remove-Item -LiteralPath (Split-Path $env:GAMP_FILE)";

const APPIMAGE: &str = r#"while kill -0 "$GAMP_PID" 2>/dev/null; do sleep 0.3; done
# Beside the old one first (often another drive), so a full one leaves Gamp as it was.
if chmod +x "$GAMP_FILE" && cp "$GAMP_FILE" "$GAMP_APP.new" && mv -f "$GAMP_APP.new" "$GAMP_APP"; then rm -f "$GAMP_FILE"; else rm -f "$GAMP_APP.new"; fi
rmdir "$(dirname "$GAMP_FILE")"
"$GAMP_APP" &"#;

fn finish(mut shell: std::process::Command, file: &Path, app: &Path) -> std::io::Result<std::process::Child> {
    shell.env("GAMP_PID", std::process::id().to_string()).env("GAMP_FILE", file).env("GAMP_APP", app).spawn()
}

fn sh(script: &str) -> std::process::Command {
    let mut c = std::process::Command::new("sh");
    c.arg("-c").arg(script);
    c
}

/// The AppImage this program runs from. (A terminal that is one itself hands
/// its own APPIMAGE on to what is started in it: Gamp from the .deb, say.)
fn this_appimage() -> Option<PathBuf> {
    appimage(std::env::var_os("APPIMAGE")?.into(), std::env::var_os("APPDIR")?.into(), &std::env::current_exe().ok()?)
}

fn appimage(image: PathBuf, mounted: PathBuf, exe: &Path) -> Option<PathBuf> {
    exe.starts_with(mounted.canonicalize().unwrap_or(mounted)).then_some(image)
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
        if self.update_coming {
            return;
        }
        self.update_checked = std::time::Instant::now();
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Checked(check(), said));
            crate::backend::wake();
        });
    }

    pub fn update_poll(&mut self) {
        let Some(rx) = &self.update_rx else { return };
        let msgs: Vec<Msg> = rx.try_iter().collect();
        for m in msgs {
            if matches!(m, Msg::Ready(..) | Msg::Failed(_) | Msg::Refused) {
                self.update_coming = false;
            }
            match m {
                Msg::Checked(Ok(Some(r)), said) => {
                    // Told, and asked, once for each version.
                    let before = self.update.as_ref().filter(|u| u.version == r.version);
                    let (told, asked) = (before.is_some(), before.is_some_and(|u| u.urgent));
                    if said || !told {
                        self.main.message = Some(gamp_ui::lang::tmf("GAMP {} IS OUT - RIGHT-CLICK › UPDATE", &[&r.version]));
                        self.message_until = Some(std::time::Instant::now() + Duration::from_secs(8));
                    }
                    self.update = Some(r.clone());
                    self.main.update = true;
                    if self.update_now {
                        self.update_install();
                    } else if said || r.urgent && !asked {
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
                    if self.update_now {
                        eprintln!("Can't check for updates: {e}");
                        self.quit = true;
                    }
                    if said {
                        self.say_f("CAN'T CHECK FOR UPDATES: {}", &[&e]);
                    }
                }
                Msg::Progress(p) => {
                    self.main.message = Some(gamp_ui::lang::tmf("DOWNLOADING UPDATE {}%", &[&p]));
                    // Until the next step, also when that takes a while.
                    self.message_until = Some(std::time::Instant::now() + Duration::from_secs(60));
                }
                Msg::Ready(file, r) => self.update_apply(&file, &r),
                Msg::Failed(e) if self.update_now => self.update_off(&e),
                Msg::Failed(e) => self.update_by_hand(&gamp_ui::lang::tmf("UPDATE FAILED ({})", &[&e])),
                // Not the download page: the same file is on it.
                Msg::NoInstaller => {
                    let v = self.update.as_ref().map(|r| r.version.clone()).unwrap_or_default();
                    self.update_by_hand(&gamp_ui::lang::tmf("GAMP {} DIDN'T INSTALL", &[&v]));
                }
                Msg::Refused if self.update_now => self.update_off("it isn't signed by Gamp's maker"),
                Msg::Refused => self.say("UPDATE NOT INSTALLED: IT ISN'T SIGNED BY GAMP'S MAKER"),
            }
            self.mark(crate::app::Kind::Main);
        }
    }

    /// `gamp --update` didn't work: said in the terminal, and no second Gamp stays open.
    fn update_off(&mut self, why: &str) {
        eprintln!("The update wasn't installed: {why}");
        self.quit = true;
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
        // (Also while one waits: the next may be urgent.)
        if self.update_checked.elapsed() >= CHECK_EVERY && std::env::var_os("GAMP_NO_UPDATE_CHECK").is_none() {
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
            // Can't save: in `cant_save`, with what it was.
            if text.starts_with("CAN'T") && text != "CAN'T PLAY: {}" && text != "CAN'T SAVE: {}" {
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

    /// `what` is one of Gamp's own words; the report has it and the kind of error,
    /// never the error's text.
    pub(crate) fn cant_save(&mut self, what: &'static str, e: &std::io::Error) {
        self.problem("CAN'T SAVE: {}", Some(crate::stats::why_io(what, e)));
        self.say_f("CAN'T SAVE: {}", &[e]);
    }

    /// Downloads the new version, then installs it.
    pub fn update_install(&mut self) {
        let Some(r) = self.update.clone() else { return self.update_check(true) };
        let Some((name, url)) = r.asset.clone() else {
            crate::backend::open_in_browser(&r.page);
            if self.update_now {
                return self.update_off("there is no file for this computer; see the download page");
            }
            return self.say("OPENED THE DOWNLOAD PAGE");
        };
        // A second click doesn't start it over.
        if std::mem::replace(&mut self.update_coming, true) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        self.say("DOWNLOADING UPDATE…");
        std::thread::spawn(move || {
            let got = private_dir().map_err(|e| e.to_string()).and_then(|dir| {
                let file = dir.join(&name);
                download(&url, &r.sha256, &file, &tx).map(|_| file).inspect_err(|_| {
                    let _ = std::fs::remove_dir_all(&dir);
                })
            });
            let got = got.map_err(Msg::Failed).and_then(|file| {
                if cfg!(windows) && !installer_signed_by_us(&file) {
                    let _ = file.parent().map(std::fs::remove_dir_all);
                    return Err(Msg::Refused);
                }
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
    pub(crate) fn update_apply(&mut self, file: &Path, r: &Release) {
        // Gamp closes for it (not for a .deb): not while that would lose what can't
        // be saved. Before the script starts, which waits for Gamp to close.
        let closes = !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("deb"));
        if let Err(e) = self.try_save().or_else(|e| if self.update_now || !closes { Ok(()) } else { Err(e) }) {
            let _ = file.parent().map(std::fs::remove_dir_all);
            self.cant_save("session", &e);
            // (By hand it still goes: the new version may be what helps.)
            return self.update_by_hand(&gamp_ui::lang::tmf("CAN'T SAVE: {}", &[&e]));
        }
        let result: Result<(), String> = if cfg!(target_os = "macos") {
            match this_bundle() {
                None => Err("run Gamp from its .app to update it".into()),
                // Run from the disk image, or from where macOS keeps apps that
                // weren't moved (App Translocation): nothing can be replaced there.
                Some(app) if !can_write_beside(&app) => Err("Gamp can't replace itself where it is".into()),
                Some(app) => finish(sh(MAC), file, &app).map(|_| ()).map_err(|e| e.to_string()),
            }
        } else if cfg!(windows) {
            std::env::current_exe().and_then(|exe| finish(windows_shell(WINDOWS), file, &exe)).map(|_| ()).map_err(|e| e.to_string())
        } else if let Some(image) = this_appimage().filter(|_| file.extension().is_some_and(|e| e.eq_ignore_ascii_case("appimage"))) {
            finish(sh(APPIMAGE), file, Path::new(&image)).map(|_| ()).map_err(|e| e.to_string())
        } else {
            // A .deb needs the system's installer (and your password).
            let (tx, rx) = mpsc::channel();
            self.update_rx = Some(rx);
            let file = file.to_path_buf();
            std::thread::spawn(move || {
                // It says so at once when nothing opens such a file; later, it's the installer that ended.
                let start = std::time::Instant::now();
                let opened = std::process::Command::new("xdg-open").arg(&file).status().is_ok_and(|s| s.success());
                if !opened && start.elapsed() < Duration::from_secs(10) {
                    let _ = tx.send(Msg::NoInstaller);
                }
            });
            self.say_f("OPENED GAMP {} IN YOUR SOFTWARE INSTALLER", &[&r.version]);
            if self.update_now {
                println!("Opened Gamp {} in your software installer", r.version);
                std::thread::sleep(Duration::from_secs(1)); // (it is being started)
                self.quit = true;
            }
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
            Err(e) if self.update_now => self.update_off(&e),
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

    /// A server for one file. `slow`: connections that crawl; `quiet`: ones that stop half way.
    fn server(data: Vec<u8>, slow: &'static [usize], quiet: &'static [usize]) -> (String, std::sync::Arc<std::sync::Mutex<Vec<usize>>>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", l.local_addr().unwrap());
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = asked.clone();
        std::thread::spawn(move || {
            for (i, s) in l.incoming().enumerate() {
                let (mut s, data, seen) = (s.unwrap(), data.clone(), seen.clone());
                std::thread::spawn(move || {
                    let mut b = [0; 4096];
                    let n = s.read(&mut b).unwrap();
                    let q = String::from_utf8_lossy(&b[..n]).to_lowercase();
                    let from: usize = q.split("bytes=").nth(1).and_then(|r| r.split('-').next()?.parse().ok()).unwrap_or(0);
                    seen.lock().unwrap().push(from);
                    let rest = &data[from..];
                    let _ = write!(s, "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", rest.len());
                    if quiet.contains(&i) {
                        let _ = s.write_all(&rest[..rest.len() / 2]);
                        std::thread::sleep(Duration::from_secs(30));
                    } else if slow.contains(&i) {
                        for c in rest.chunks(2000) {
                            if s.write_all(c).is_err() {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    } else {
                        let _ = s.write_all(rest);
                    }
                });
            }
        });
        (url, asked)
    }

    fn fetched(name: &str, data: &[u8], url: &str, sum: &str) -> (Result<(), String>, bool, Vec<u8>) {
        let to = std::env::temp_dir().join(format!("gamp-download-{name}-{}", std::process::id()));
        let (tx, rx) = mpsc::channel();
        let r = download(url, sum, &to, &tx);
        let full = rx.try_iter().any(|m| matches!(m, Msg::Progress(100)));
        let got = std::fs::read(&to).unwrap_or_default();
        let _ = std::fs::remove_file(&to);
        assert!(r.is_err() || got == data);
        (r, full, got)
    }

    #[test]
    fn a_crawling_or_quiet_download_goes_on_over_a_new_connection() {
        let data: Vec<u8> = (0..900_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let sum = hex(&<sha2::Sha256 as sha2::Digest>::digest(&data));
        let (url, asked) = server(data.clone(), &[0, 1], &[2]);
        let start = std::time::Instant::now();
        let (r, full, _) = fetched("slow", &data, &url, &sum);
        assert_eq!((r, full), (Ok(()), true));
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 4, "{asked:?}");
        assert!(asked.windows(2).all(|w| w[0] < w[1]), "each goes on from where the last one was: {asked:?}");
        assert!(start.elapsed() < Duration::from_secs(20));
    }

    /// Nothing comes any more, however often it's asked: it ends, and says so.
    #[test]
    fn a_dead_download_is_given_up() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", l.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for s in l.incoming() {
                held.push(s); // taken, never answered
            }
        });
        let start = std::time::Instant::now();
        assert!(fetched("dead", b"", &url, "").0.is_err());
        assert!(start.elapsed() < Duration::from_secs(40), "{:?}", start.elapsed());
    }

    /// Everybody's line being slow is no reason never to finish.
    #[test]
    fn a_slow_line_still_gets_there() {
        let data = vec![5u8; 260_000];
        let sum = hex(&<sha2::Sha256 as sha2::Digest>::digest(&data));
        let (url, asked) = server(data.clone(), &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9], &[]);
        assert_eq!(fetched("line", &data, &url, &sum).0, Ok(()));
        assert_eq!(asked.lock().unwrap().len() as u32, SWAPS + 1);
    }

    /// The real thing: `GAMP_TEST_ASSET=setup.exe cargo test -p gamp real_downloads -- --ignored --nocapture`
    #[test]
    #[ignore = "downloads the latest release eight times"]
    fn real_downloads() {
        let r: serde_json::Value = client(Duration::from_secs(20)).get(API).send().unwrap().json().unwrap();
        let end = std::env::var("GAMP_TEST_ASSET").unwrap();
        let a = r["assets"].as_array().unwrap().iter().find(|a| a["name"].as_str().unwrap().ends_with(&end)).unwrap().clone();
        let all: Vec<_> = (0..8)
            .map(|i| {
                let (url, sum) = (a["browser_download_url"].as_str().unwrap().to_owned(), a["digest"].as_str().unwrap().replace("sha256:", ""));
                std::thread::spawn(move || {
                    let to = std::env::temp_dir().join(format!("gamp-real-{i}-{}", std::process::id()));
                    let (tx, _rx) = mpsc::channel();
                    let start = std::time::Instant::now();
                    let r = download(&url, &sum, &to, &tx);
                    println!("{i}: {r:?} in {:.0?}", start.elapsed());
                    let _ = std::fs::remove_file(&to);
                    r
                })
            })
            .collect();
        assert!(all.into_iter().all(|t| t.join().unwrap().is_ok()));
    }

    #[test]
    fn a_second_click_leaves_the_download_alone_and_its_progress_stays() {
        let mut app = App::new(gamp_audio::OutputKind::Null, None).unwrap();
        app.update = Some(Release { version: "9.0.0".into(), page: String::new(), asset: Some(("x".into(), "http://127.0.0.1:1/x".into())), sha256: String::new(), notes: String::new(), urgent: false });
        let (tx, rx) = mpsc::channel();
        (app.update_rx, app.update_coming) = (Some(rx), true);
        app.update_install();
        app.update_check(true);
        tx.send(Msg::Progress(7)).unwrap();
        app.update_poll();
        assert_eq!(app.main.message.as_deref(), Some("DOWNLOADING UPDATE 7%"));
        assert!(app.message_until.unwrap() > std::time::Instant::now() + Duration::from_secs(30));
        // Failed: the button may start it again.
        tx.send(Msg::Refused).unwrap();
        app.update_poll();
        assert!(!app.update_coming);
    }

    #[test]
    fn a_download_that_is_not_the_listed_file_is_refused() {
        let data = vec![1u8; 5000];
        let (url, _) = server(data.clone(), &[], &[]);
        for sum in ["", "00"] {
            assert_eq!(fetched("sum", &data, &url, sum).0, Err("the download is damaged".into()));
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
        assert_eq!(plain_notes("- Type `nas.example`."), "• Type nas.example.");
    }

    #[test]
    fn a_start_after_an_update_knows_whether_it_took() {
        let r = Release { version: "0.4.0".into(), page: String::new(), asset: None, sha256: String::new(), notes: String::new(), urgent: false };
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

    /// GAMP_TEST_EXE=<installer> GAMP_TEST_EXPECT=true|false, on Windows.
    #[test]
    #[ignore]
    fn an_installer_by_hand() {
        let got = installer_signed_by_us(Path::new(&std::env::var("GAMP_TEST_EXE").unwrap()));
        assert_eq!(got.to_string(), std::env::var("GAMP_TEST_EXPECT").unwrap());
    }

    /// An installer nobody signed is never run, whatever its checksum says.
    #[cfg(windows)]
    #[test]
    fn an_unsigned_installer_is_refused() {
        let dir = private_dir().unwrap();
        let file = dir.join("it's 100% $new.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &file).unwrap();
        assert!(!installer_signed_by_us(&file));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Done or not, the update leaves no folder in the temporary one.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_finished_update_leaves_no_folder() {
        let (dir, place) = (private_dir().unwrap(), std::env::temp_dir().join(format!("gamp-place-{}", std::process::id())));
        let (new, app) = (dir.join("new.app"), place.join("Gamp.app"));
        for d in [&new, &app] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(new.join("a"), "new").unwrap();
        let done = finish(sh(&MAC.replace("kill -0", "false").replace("open ", "true ")), &new, &app).unwrap().wait().unwrap();
        let (there, left) = (app.join("a").exists(), dir.exists());
        let _ = (std::fs::remove_dir_all(&dir), std::fs::remove_dir_all(&place));
        assert!(done.success() && there && !left, "installed {there}, folder left {left}");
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

    /// Killed while the new app is copied (log out, shut down, power cut): something must be there to open.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_update_cut_off_half_way_leaves_a_whole_app() {
        let dir = private_dir().unwrap();
        let (new, app) = (dir.join("new.app"), dir.join("Gamp.app"));
        for (d, what) in [(&new, "new"), (&app, "old")] {
            std::fs::create_dir(d).unwrap();
            for f in ["a", "b", "c"] {
                std::fs::write(d.join(f), what).unwrap();
            }
        }
        // `cp` as it is after one file of three: the copy is made slowly, so the script can be stopped during it.
        let script = format!("cp() {{ mkdir \"$3\"; /bin/cp \"$2/a\" \"$3/a\"; sleep 20; }}\n{}", MAC.replace("kill -0", "false").replace("open ", "true "));
        let mut sh = finish(sh(&script), &new, &app).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        sh.kill().unwrap();
        let _ = sh.wait();
        let there: Vec<_> = ["a", "b", "c"].iter().filter(|f| app.join(f).exists()).collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(there.len(), 3, "Gamp.app holds only {there:?}");
    }

    /// APPIMAGE belongs to whatever AppImage started us (a terminal, an editor), not always to Gamp.
    #[test]
    fn another_programs_appimage_is_not_ours() {
        let of = |exe: &str| appimage("/home/ann/Some.AppImage".into(), "/tmp/.mount_SomeAb".into(), Path::new(exe));
        assert_eq!(of("/tmp/.mount_SomeAb/usr/bin/gamp"), Some("/home/ann/Some.AppImage".into()));
        assert_eq!(of("/usr/bin/gamp"), None);
    }

    /// A failed download leaves nothing behind.
    #[test]
    fn a_failed_download_is_cleaned_up() {
        let data = vec![7u8; 3_000_000];
        let (url, _) = server(data, &[], &[]);
        let mut app = App::new(gamp_audio::OutputKind::Null, None).unwrap();
        app.update = Some(Release { version: "9.0.0".into(), page: String::new(), asset: Some(("Gamp.dmg".into(), url)), sha256: "00".into(), notes: String::new(), urgent: false });
        app.update_install();
        // (Read here, not by update_poll, which would open the browser.)
        let rx = app.update_rx.take().unwrap();
        loop {
            match rx.recv_timeout(Duration::from_secs(20)).unwrap() {
                Msg::Progress(_) => {}
                Msg::Failed(e) => break assert_eq!(e, "the download is damaged"),
                _ => panic!("not expected"),
            }
        }
        let mine = format!("gamp-update-{}-", std::process::id());
        let left: Vec<_> = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&mine)).filter_map(|e| std::fs::metadata(e.path().join("Gamp.dmg")).ok()).map(|m| m.len()).collect();
        assert!(left.is_empty(), "left in the temporary folder: {left:?} bytes");
    }
}
