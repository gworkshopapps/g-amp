//! Dialogs: pick files or a folder, save a file, the update question.
//! On macOS they open just after the event that asked for them, from the
//! main queue: opened during it, Gamp stays mid-event for as long as the
//! dialog is up, and winit aborts if a window changes screens meanwhile
//! (a change of scale can't wait its turn). The answer comes back as an
//! event. On Linux they have a thread of their own, and answer the same
//! way, and so do the questions on Windows. Its file dialogs open at once.

use std::path::{Path, PathBuf};

use gamp_ui::lang::t;

use crate::playlist;

#[derive(Clone, Debug)]
pub enum Ask {
    OpenFiles { replace: bool },
    OpenFolder { replace: bool },
    PlaylistFile,
    SkinFile,
    PresetFile,
    MusicFolder,
    SavePlaylist,
    SavePreset,
    /// "Gamp X is out: update now?", with what's new.
    Update(String),
    /// First start: about usage and problem reports (yes: keep them on).
    Stats,
    /// Delete my data? (yes: delete).
    Forget,
}

impl Ask {
    /// A question with two buttons, not a file dialog.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn is_question(&self) -> bool {
        matches!(self, Ask::Update(_) | Ask::Stats | Ask::Forget)
    }
}

#[derive(Debug)]
pub struct Answer {
    pub ask: Ask,
    /// What was picked (empty when cancelled).
    pub paths: Vec<PathBuf>,
    /// Update now (the update question).
    pub yes: bool,
}

/// Two buttons with their own words. Closed any other way, it's a no.
#[cfg(not(target_os = "macos"))]
fn question(warning: bool, title: &str, text: &str, yes: &str, no: &str) -> bool {
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
    let level = if warning { MessageLevel::Warning } else { MessageLevel::Info };
    let answer = MessageDialog::new().set_level(level).set_title(title).set_description(text).set_buttons(MessageButtons::OkCancelCustom(yes.into(), no.into())).show();
    matches!(answer, MessageDialogResult::Ok | MessageDialogResult::Yes) || answer == MessageDialogResult::Custom(yes.into())
}

/// The same as a window of Gamp's own: rfd lets the system show it, where it
/// stays open when Gamp closes, and holds up everything in Gamp meanwhile.
#[cfg(target_os = "macos")]
fn question(warning: bool, title: &str, text: &str, yes: &str, no: &str) -> bool {
    use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertStyle};
    use objc2_foundation::NSString;
    let Some(mtm) = objc2::MainThreadMarker::new() else { return false };
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(if warning { NSAlertStyle::Warning } else { NSAlertStyle::Informational });
    alert.setMessageText(&NSString::from_str(title));
    alert.setInformativeText(&NSString::from_str(text));
    alert.addButtonWithTitle(&NSString::from_str(yes));
    // Escape says no, whatever the button is called.
    alert.addButtonWithTitle(&NSString::from_str(no)).setKeyEquivalent(&NSString::from_str("\u{1b}"));
    alert.runModal() == NSAlertFirstButtonReturn
}

/// Windows: the open question comes to the front of Gamp's own windows, which
/// a click brings forward together (and which may be always on top).
#[cfg(windows)]
pub fn question_front(on_top: bool) {
    use std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowExW(parent: *mut c_void, after: *mut c_void, class: *const u16, title: *const u16) -> *mut c_void;
        fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
        fn SetWindowPos(window: *mut c_void, after: *mut c_void, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
    }
    const NOSIZE_NOMOVE_NOACTIVATE: u32 = 0x1 | 0x2 | 0x10;
    let class: Vec<u16> = "#32770\0".encode_utf16().collect(); // every dialog's
    let mut w = std::ptr::null_mut();
    loop {
        w = unsafe { FindWindowExW(std::ptr::null_mut(), w, class.as_ptr(), std::ptr::null()) };
        if w.is_null() {
            return;
        }
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(w, &mut process) };
        if process == std::process::id() {
            let after = if on_top { -1isize } else { 0 } as *mut c_void; // HWND_TOPMOST, HWND_TOP
            unsafe { SetWindowPos(w, after, 0, 0, 0, 0, NOSIZE_NOMOVE_NOACTIVATE) };
        }
    }
}

/// Shows the dialog and waits for it. `data`: Gamp's folder, where saved
/// playlists and presets go.
pub fn run(ask: Ask, data: &Path) -> Answer {
    use rfd::FileDialog;
    let one = |p: Option<PathBuf>| p.into_iter().collect::<Vec<_>>();
    let save = |title: &str, sub: &str, kind: &str, ext: &str, name: &str| {
        let dir = data.join(sub);
        let _ = std::fs::create_dir_all(&dir);
        one(FileDialog::new().set_title(title).set_directory(&dir).add_filter(kind, &[ext]).set_file_name(name).save_file())
    };
    let mut yes = false;
    let paths = match &ask {
        Ask::OpenFiles { .. } => FileDialog::new()
            .set_title(t("Open files"))
            .add_filter(t("Audio and playlists"), &[playlist::AUDIO, &["cue"], playlist::LISTS].concat())
            .add_filter(t("Winamp skins"), &["wsz", "zip"])
            .pick_files()
            .unwrap_or_default(),
        Ask::OpenFolder { .. } => one(FileDialog::new().set_title(t("Open a folder")).pick_folder()),
        Ask::PlaylistFile => one(FileDialog::new().add_filter(t("Playlists"), playlist::LISTS).pick_file()),
        Ask::SkinFile => one(FileDialog::new().add_filter(t("Winamp skins"), &["wsz", "zip"]).pick_file()),
        Ask::PresetFile => one(FileDialog::new().add_filter(t("Winamp EQ presets"), &["eqf", "q1"]).pick_file()),
        Ask::MusicFolder => one(FileDialog::new().set_title(t("Add a music folder")).pick_folder()),
        Ask::SavePlaylist => save(t("Save playlist"), "playlists", t("M3U playlist"), "m3u8", &format!("{}.m3u8", t("My playlist"))),
        Ask::SavePreset => save(t("Save equalizer preset"), "presets", t("Winamp EQ preset"), "eqf", &format!("{}.eqf", t("My preset"))),
        Ask::Update(text) => {
            yes = question(false, t("A new Gamp is out"), text, t("Update now"), t("Later"));
            Vec::new()
        }
        Ask::Stats | Ask::Forget => {
            let (warning, title, text, ok, no) = if matches!(ask, Ask::Stats) {
                (false, t("Usage and problem reports"), format!("{}\n\n{}", t("To make Gamp better, it counts each time it opens (with its version, your system and language) and sends a short report when something goes wrong: the error message, Gamp's version and your system. Never your music, file names, accounts or addresses, and nothing that says who sent it. Problem reports are kept for 30 days."), t("Options › Help improve Gamp: send usage and problem reports turns this off, and Options › Delete my data… erases what Gamp keeps on this computer.")), t("Got it"), t("Turn off"))
            } else {
                (true, t("Delete my data"), t("Gamp will forget everything on this computer: settings, sign-ins, playlists and skins, then close. This can't be undone.").to_string(), t("Delete"), t("Cancel"))
            };
            yes = question(warning, title, &text, ok, no);
            Vec::new()
        }
    };
    Answer { ask, paths, yes }
}
