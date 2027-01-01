// "Sing unto him a new song; play skilfully with a loud noise." Psalm 33:3 (KJV)
//! Gamp: the classic Winamp 2 player, rebuilt natively in Rust.
//!
//! Each Winamp window is its own borderless OS window, drawn pixel for
//! pixel by gamp-ui from a classic skin, and playback is gamp-audio's own
//! engine. Nothing here runs in a web view.

// No console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod backend;
mod clipboard;
mod dialog;
mod drop;
mod eqf;
mod info;
mod tagedit;
mod jump;
mod remote;
#[cfg(test)]
mod review_tests;
mod kbd;
mod keys;
mod layout;
mod library;
mod longform;
mod media;
mod playlist;
mod selftest;
mod session;
mod social;
mod update;
mod stats;
mod stream;
mod win;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gamp_audio::OutputKind;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

use app::{App, Kind, TICK};
use backend::{Backend, UserEvent};

struct Shell {
    app: App,
    started: bool,
    /// When animation next steps (marquee, visualizers, time).
    next_tick: Instant,
    /// G-Drop steps on its own, faster clock; the rest stays at TICK.
    next_drop: Instant,
}

impl ApplicationHandler<UserEvent> for Shell {
    fn user_event(&mut self, _el: &ActiveEventLoop, event: UserEvent) {
        if !matches!(event, UserEvent::Wake) {
            self.app.changed();
        }
        match event {
            // A sign-in finished in the browser: come forward, refresh.
            UserEvent::Focus => {
                if let Some(w) = self.app.win(Kind::Main).and_then(|w| w.window.clone()) {
                    w.focus_window();
                }
                if let Some(b) = &self.app.backend {
                    b.refresh_sources();
                    b.config();
                }
                self.app.lib_open(library::Page::Settings, true);
            }
            UserEvent::Wake => {}
            UserEvent::Open(files) => {
                self.app.open_files(files, true);
            }
            UserEvent::Dialog(answer) => self.app.answered(answer),
            UserEvent::Remote { cmd, args, mcp, reply } => {
                let _ = reply.send(self.app.remote(&cmd, &args, mcp));
            }
            // A window off every screen comes back with the rest; otherwise
            // the windows just come forward.
            UserEvent::Reopen if self.app.window_lost() => self.app.gather(),
            UserEvent::Reopen => {
                for k in [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library, Kind::Vis] {
                    if let Some(w) = self.app.win(k).filter(|w| w.visible).and_then(|w| w.window.as_ref()) {
                        w.set_minimized(false);
                        win::order_front(w, self.app.on_top);
                    }
                }
            }
        }
    }

    /// Quit from the Dock, the menu bar (⌘Q) or a shutdown: winit's own
    /// exit paths save already, this one didn't.
    fn exiting(&mut self, _el: &ActiveEventLoop) {
        self.app.finish_saving();
        if let Err(e) = self.app.try_save() {
            log::warn!("the session can't be saved: {e}");
            // (Closed by its own button or menu, Gamp has asked.)
            #[cfg(target_os = "macos")]
            if !self.app.quit {
                dialog::tell_unsaved();
            }
        }
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if !self.started {
            self.started = true;
            self.app.open_windows(el);
            // Did an update we quit for install? Is there a newer Gamp?
            // (Quietly; it says so if there is.)
            self.app.update_now = std::env::args_os().any(|a| a == "--update");
            if self.app.update_now {
                self.app.update_check(true);
            } else if std::env::var_os("GAMP_NO_UPDATE_CHECK").is_none() {
                if !self.app.update_after_restart() {
                    self.app.update_check(false);
                }
                self.app.stats_start();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(k) = self.app.kind_of(id) else { return };
        let app = &mut self.app;
        // The library redraws on what happens to it (and on replies), not every tick.
        if k == Kind::Library && !matches!(event, WindowEvent::RedrawRequested) || matches!(k, Kind::Menu(_)) && matches!(event, WindowEvent::MouseInput { .. }) {
            app.mark(Kind::Library);
        }
        if matches!(event, WindowEvent::MouseInput { .. } | WindowEvent::KeyboardInput { .. }) {
            app.stirred = Instant::now();
        }
        if matches!(event, WindowEvent::MouseInput { .. } | WindowEvent::KeyboardInput { .. } | WindowEvent::MouseWheel { .. } | WindowEvent::DroppedFile(_) | WindowEvent::Moved(_)) {
            app.changed();
        }
        match event {
            WindowEvent::CloseRequested => {
                if k == Kind::Main {
                    app.close();
                } else if let Kind::Menu(_) = k {
                    app.close_menus();
                } else if k == Kind::Jump {
                    app.jump_show(false);
                } else if k == Kind::Info {
                    app.info_hide();
                }
            }
            WindowEvent::RedrawRequested => app.redraw(k),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => app.mark(k),
            WindowEvent::Moved(p) => app.moved(k, p),
            WindowEvent::Focused(f) => app.set_focus(k, f),
            WindowEvent::Occluded(o) => app.occluded(k, o),
            WindowEvent::ModifiersChanged(m) => app.modifiers = m.state(),
            WindowEvent::CursorMoved { position, .. } => app.cursor_moved(k, position.x, position.y, Some(el)),
            WindowEvent::MouseInput { state, button, .. } => {
                app.find_pointer(k);
                match (button, state) {
                    (MouseButton::Left, ElementState::Pressed) => app.press(k, Some(el)),
                    (MouseButton::Left, ElementState::Released) => app.release(k, Some(el)),
                    (MouseButton::Right, ElementState::Pressed) if !matches!(k, Kind::Menu(_)) => app.context_menu(k, Some(el)),
                    _ => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y as f64,
                    MouseScrollDelta::PixelDelta(p) => p.y / 20.0,
                };
                app.wheel(k, lines);
            }
            // (Synthetic: a key still held down when a window gets the focus, said again to
            // that window. Alt+L would open the library and then press L in it.)
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } if event.state == ElementState::Pressed => {
                use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
                app.bare_key = Some(event.key_without_modifiers());
                app.key_in(k, &event.logical_key, event.text.as_deref(), Some(el));
            }
            WindowEvent::Ime(e) => app.ime(k, e),
            WindowEvent::DroppedFile(path) => app.dropped(k, path),
            _ => {}
        }
        if app.quit {
            app.save_session();
            el.exit();
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let app = &mut self.app;
        app.flush_drops();
        app.ime_tick();
        win::release_closed();
        // Animate on a clock, not on every event (redraws are events too).
        let now = Instant::now();
        let late = now >= self.next_tick;
        if late {
            app.tick();
            self.next_tick = now + TICK;
        }
        let drop = app.drop_animating();
        if drop && now >= self.next_drop {
            app.mark(Kind::Vis);
            self.next_drop = now + app.drop_tick();
        }
        for k in app.dirty_kinds() {
            match k {
                Kind::Menu(_) => app.redraw(k),
                _ => {
                    if let Some(w) = app.win(k) {
                        w.request_redraw();
                    }
                }
            }
        }
        if app.quit {
            app.save_session();
            el.exit();
        }
        app.save_tick();
        // Wake often only while something moves; idle is idle.
        el.set_control_flow(if app.busy() || !late { ControlFlow::WaitUntil(if drop { self.next_tick.min(self.next_drop) } else { self.next_tick }) } else { ControlFlow::Wait });
    }
}

/// A crash leaves its message and place in `crash.log` (the app is
/// stripped, but the message and source line survive); the next launch
/// returns it, once, as the error to report.
fn crash_log(data: &std::path::Path) -> Option<String> {
    let path = data.join("crash.log");
    let last = std::fs::read_to_string(&path).ok().filter(|s| !s.trim().is_empty());
    let _ = std::fs::remove_file(&path);
    let write = path.clone();
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if info.location().is_some_and(|l| only_media_keys(l.file()) || l.file().contains("lofty-")) {
            // (A damaged file lofty panics on is caught in gamp_core::library::read_tags.)
            log::info!("not a crash: {info}");
            return;
        }
        let text = format!("Gamp {} crashed: {info}\n", env!("CARGO_PKG_VERSION"));
        let _ = std::fs::write(&write, text.replace('\n', " ").trim().to_owned() + "\n");
        prev(info);
    }));
    last.map(|t| format!("CAN'T GO ON (CRASHED LAST TIME): {}", t.trim().trim_start_matches(&format!("Gamp {} crashed: ", env!("CARGO_PKG_VERSION")))))
}

/// Linux media keys run on souvlaki's own thread, which panics when D-Bus
/// fails (no session bus, or another Gamp has the name). Only that thread
/// ends and Gamp plays on, so it isn't a crash.
fn only_media_keys(file: &str) -> bool {
    file.contains("/souvlaki-") && file.ends_with("/mpris/zbus.rs")
}

#[cfg(not(target_os = "linux"))]
fn event_loop() -> anyhow::Result<EventLoop<UserEvent>> {
    Ok(EventLoop::with_user_event().build()?)
}

/// On a Wayland desktop Gamp goes through XWayland where there is one: a
/// Wayland program can't place or hide its own windows, so they would all open
/// at once, in a pile. `GAMP_WAYLAND=1` asks for Wayland itself (sharper on
/// some high-resolution screens).
#[cfg(target_os = "linux")]
fn event_loop() -> anyhow::Result<EventLoop<UserEvent>> {
    use std::os::unix::process::CommandExt;
    use winit::platform::x11::EventLoopBuilderExtX11;
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    let through_x = !set("GAMP_WAYLAND") && (set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET")) && x11rb::connect(None).is_ok();
    let mut builder = EventLoop::with_user_event();
    if through_x {
        builder.with_x11();
    }
    match builder.build() {
        // An X library is missing. winit makes only one event loop in a
        // program's life, so Gamp starts over, on Wayland.
        Err(e) if through_x => {
            log::warn!("no windows through XWayland ({e}); using Wayland");
            Err(std::process::Command::new(std::env::current_exe()?).args(std::env::args_os().skip(1)).env("GAMP_WAYLAND", "1").exec().into())
        }
        el => Ok(el?),
    }
}

fn main() -> anyhow::Result<()> {
    let given: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    // (A file name needn't be valid text on Linux.)
    let args: Vec<String> = given.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    if let Some(code) = remote::cli(&args) {
        std::process::exit(code);
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,librespot=warn")).init();
    if args.iter().any(|a| a == "--selftest") {
        return selftest::run();
    }
    if args.iter().any(|a| a == "--version") {
        println!("Gamp {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let files: Vec<PathBuf> = given.iter().zip(&args).filter(|(_, a)| !a.starts_with("--") && !a.starts_with("-psn_")).map(|(g, _)| PathBuf::from(g)).collect();
    let updating = args.iter().any(|a| a == "--update");
    if !updating && remote::hand_over(&files) == remote::Open::Took {
        return Ok(());
    }
    let el = event_loop()?;
    #[cfg(target_os = "macos")]
    finder::listen(el.create_proxy());
    let data = app::data_dir();
    if std::env::var_os("WINAMP_DATA").is_none() || std::env::var_os("GAMP_PASSWORD_STORE").is_some() {
        gamp_core::vault::use_password_store();
    }
    let crashed = crash_log(&data);
    // The sources, sign-ins and streaming; Gamp still plays files without it.
    backend::wake_through(el.create_proxy());
    let mut started = Backend::start(data.clone(), Some(el.create_proxy()));
    // Its place is taken since a moment ago: by another Gamp starting (several
    // files opened together), or by one that is still closing.
    let waiting = Instant::now();
    while started.is_err() && !updating && waiting.elapsed() < Duration::from_secs(8) {
        match remote::hand_over(&files) {
            remote::Open::Took => return Ok(()),
            remote::Open::Strange => break,
            remote::Open::Nobody => {}
        }
        std::thread::sleep(Duration::from_millis(200));
        started = Backend::start(data.clone(), Some(el.create_proxy()));
    }
    if started.is_err() && !updating {
        // Another program, or the Gamp of somebody else signed in here, has the port.
        started = Backend::start_on(data.clone(), Some(el.create_proxy()), gamp_core::port(), true);
    }
    let backend = match started {
        Ok(b) => Some(b),
        Err(e) => {
            log::warn!("music sources unavailable: {e}");
            None
        }
    };
    let mut app = App::new(OutputKind::Device, backend)?;
    app.proxy = Some(el.create_proxy());
    // Crashed last time: that's the error Report a problem… sends.
    app.crashed = crashed.clone();
    app.last_error = crashed;
    app.set_lang(None);
    app.session = app.load_session();
    if !files.is_empty() {
        app.open_files(files, true);
        app.batch = Some(Instant::now());
    }
    // Nothing to play yet: show where music comes from.
    app.lib_open_at_start = app.playlist.entries.is_empty() && app.opening.is_empty() && app.session.is_none();
    el.run_app(&mut Shell { app, started: false, next_tick: Instant::now(), next_drop: Instant::now() })?;
    Ok(())
}

/// The Finder hands files to a running (or starting) app as an "open
/// documents" message to its delegate, not as arguments. winit's delegate
/// doesn't answer it, so Gamp adds the method to winit's delegate class.
#[cfg(target_os = "macos")]
mod finder {
    use std::ffi::{c_char, CStr};
    use std::path::PathBuf;
    use std::sync::OnceLock;

    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::{msg_send, sel};
    use winit::event_loop::EventLoopProxy;

    use crate::backend::UserEvent;

    static PROXY: OnceLock<EventLoopProxy<UserEvent>> = OnceLock::new();

    unsafe extern "C-unwind" fn open_urls(_this: *mut AnyObject, _cmd: Sel, _app: *mut AnyObject, urls: *mut AnyObject) {
        let Some(urls) = (unsafe { urls.as_ref() }) else { return };
        let count: usize = unsafe { msg_send![urls, count] };
        let files: Vec<PathBuf> = (0..count)
            .filter_map(|i| {
                let url: *mut AnyObject = unsafe { msg_send![urls, objectAtIndex: i] };
                let path: *mut AnyObject = unsafe { msg_send![url.as_ref()?, path] };
                let s: *const c_char = unsafe { msg_send![path.as_ref()?, UTF8String] };
                (!s.is_null()).then(|| PathBuf::from(unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()))
            })
            .collect();
        if let Some(p) = PROXY.get().filter(|_| !files.is_empty()) {
            let _ = p.send_event(UserEvent::Open(files));
        }
    }

    /// A Dock click on the running app.
    unsafe extern "C-unwind" fn reopen(_this: *mut AnyObject, _cmd: Sel, _app: *mut AnyObject, _visible: Bool) -> Bool {
        if let Some(p) = PROXY.get() {
            let _ = p.send_event(UserEvent::Reopen);
        }
        Bool::YES
    }

    pub fn listen(proxy: EventLoopProxy<UserEvent>) {
        let _ = PROXY.set(proxy);
        let Some(class) = AnyClass::get(c"WinitApplicationDelegate") else {
            log::warn!("no app delegate: files opened from the Finder won't arrive");
            return;
        };
        let f: unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, *mut AnyObject) = open_urls;
        // application:openURLs: is (void)(id self, SEL _cmd, NSApplication*, NSArray<NSURL*>*).
        unsafe {
            objc2::ffi::class_addMethod(class as *const AnyClass as *mut AnyClass, sel!(application:openURLs:), std::mem::transmute::<_, Imp>(f), c"v@:@@".as_ptr());
            let r: unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, Bool) -> Bool = reopen;
            let types = if cfg!(target_arch = "aarch64") { c"B@:@B" } else { c"c@:@c" };
            objc2::ffi::class_addMethod(class as *const AnyClass as *mut AnyClass, sel!(applicationShouldHandleReopen:hasVisibleWindows:), std::mem::transmute::<_, Imp>(r), types.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lost_media_keys_are_not_a_crash() {
        assert!(super::only_media_keys("/home/ann/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/souvlaki-0.8.3/src/platform/mpris/zbus.rs"));
        assert!(!super::only_media_keys("apps/gamp/src/media.rs"));
        assert!(!super::only_media_keys("/home/ann/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/zbus-3.15.2/src/connection.rs"));
    }

    /// The real thing: where there is no session bus (CI, containers) the thread ends and no crash is kept.
    #[cfg(target_os = "linux")]
    #[test]
    fn no_session_bus_leaves_no_crash_log() {
        let dir = std::env::temp_dir().join(format!("gamp-nobus-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(super::crash_log(&dir).is_none());
        let _media = crate::media::Media::start(None);
        std::thread::sleep(std::time::Duration::from_millis(500));
        let kept = dir.join("crash.log").exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!kept);
    }
}
