//! One OS window and its pixels. In tests there is no OS window: the same
//! code runs and only the presenting is skipped.

use std::num::NonZeroU32;
use std::rc::Rc;

use gamp_ui::Frame;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use winit::monitor::MonitorHandle;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowLevel};

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

// Window places and sizes are in desktop units: physical pixels, except on
// macOS, where they're points. A Mac's physical pixels depend on each
// window's display, so windows docked across a Retina and a regular screen
// would disagree on where they are, and fly apart.
const POINTS: bool = cfg!(target_os = "macos");

/// Desktop units per logical pixel on a display of scale factor `sf`.
pub fn units(sf: f64) -> f64 {
    if POINTS { 1.0 } else { sf }
}

fn desk_pos(p: PhysicalPosition<i32>, sf: f64) -> (i32, i32) {
    if POINTS {
        let l = p.to_logical::<f64>(sf);
        (l.x.round() as i32, l.y.round() as i32)
    } else {
        (p.x, p.y)
    }
}

fn desk_size(s: PhysicalSize<u32>, sf: f64) -> (i32, i32) {
    if POINTS {
        let l = s.to_logical::<f64>(sf);
        (l.width.round() as i32, l.height.round() as i32)
    } else {
        (s.width as i32, s.height as i32)
    }
}

/// A display's area (x, y, w, h), in desktop units. On a Mac, without the
/// menu bar and the Dock: macOS keeps windows out from under the menu bar,
/// so a window put there is pushed down, away from the ones docked to it.
pub fn monitor_area(m: &MonitorHandle) -> (i32, i32, i32, i32) {
    let sf = m.scale_factor();
    let ((x, y), (w, h)) = (desk_pos(m.position(), sf), desk_size(m.size(), sf));
    #[cfg(target_os = "macos")]
    if let Some(v) = visible_area((x, y, w, h)) {
        return v;
    }
    (x, y, w, h)
}

/// The visible part of the screen at `area` (top-left points).
#[cfg(target_os = "macos")]
fn visible_area(area: (i32, i32, i32, i32)) -> Option<(i32, i32, i32, i32)> {
    let mtm = objc2::MainThreadMarker::new()?;
    let screens = objc2_app_kit::NSScreen::screens(mtm);
    // AppKit counts up from the bottom of the first screen.
    let top = screens.firstObject()?.frame().size.height;
    let flip = |r: objc2_foundation::NSRect| (r.origin.x.round() as i32, (top - r.origin.y - r.size.height).round() as i32, r.size.width.round() as i32, r.size.height.round() as i32);
    let s = screens.iter().find(|s| {
        let f = flip(s.frame());
        (f.0 - area.0).abs() <= 1 && (f.1 - area.1).abs() <= 1 && (f.2 - area.2).abs() <= 1
    })?;
    Some(flip(s.visibleFrame()))
}

/// How much bigger the person has Windows write (Settings › Accessibility ›
/// Text size; the screen's own scale doesn't have it in it). 1 elsewhere: on
/// Linux it's part of the scale, on a Mac each app has its own.
pub fn text_scale() -> f64 {
    #[cfg(windows)]
    {
        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn RegGetValueW(key: isize, sub: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut u32, len: *mut u32) -> i32;
        }
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (mut percent, mut len) = (0u32, 4u32);
        // HKEY_CURRENT_USER, a DWORD (RRF_RT_REG_DWORD); both names end in 0 and outlive the call.
        let r = unsafe { RegGetValueW(0x8000_0001u32 as i32 as isize, wide("Software\\Microsoft\\Accessibility").as_ptr(), wide("TextScaleFactor").as_ptr(), 0x10, std::ptr::null_mut(), &mut percent, &mut len) };
        if r == 0 && (100..=225).contains(&percent) {
            return percent as f64 / 100.0;
        }
    }
    1.0
}

/// Windows zooms and fades every new window in; a menu just appears.
/// (Asked of the window before it first shows.)
#[cfg(windows)]
fn no_animation(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attribute: u32, value: *const std::ffi::c_void, size: u32) -> i32;
    }
    const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;
    if let Ok(RawWindowHandle::Win32(h)) = window.window_handle().map(|h| h.as_raw()) {
        let on: i32 = 1;
        // SAFETY: a live window's handle, and a BOOL of the size given.
        unsafe { DwmSetWindowAttribute(h.hwnd.get(), DWMWA_TRANSITIONS_FORCEDISABLED, (&on as *const i32).cast(), 4) };
    }
}

/// Gamp's icon for the taskbar (Windows, Linux).
fn icon() -> Option<winit::window::Icon> {
    static PNG: &[u8] = include_bytes!("../../../assets/logo/gamp-icon-256.png");
    let img = image::load_from_memory(PNG).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    winit::window::Icon::from_rgba(img.into_raw(), w, h).ok()
}

pub struct Win {
    pub window: Option<Rc<Window>>,
    surface: Option<Surface>,
    pub frame: Frame,
    /// Pointer in frame (1×) pixels.
    pub cursor: (i32, i32),
    /// Pointer in the window's physical pixels.
    pub local: (f64, f64),
    /// Outer position, desktop units (tracked; set when we move it).
    pub pos: (i32, i32),
    /// Where the system last said the window is. On X11 a move lands a
    /// little after we ask for it, and the pointer stays measured from here
    /// until it does.
    seen: Option<(i32, i32)>,
    pub visible: bool,
    /// Fully covered or on another Space: nothing to draw for.
    pub occluded: bool,
    pub dirty: bool,
    /// It got or lost the focus: its title bar is drawn even when the system
    /// says it's covered (macOS doesn't always say when it no longer is).
    pub refocused: bool,
    /// Shrinks a frame drawn bigger than the window (kept for its sizes).
    shrink: Option<gamp_ui::frame::Resampler>,
    /// The system's input method may compose text here.
    pub ime: bool,
    /// It was just switched on, with the focus already here (X11: see `x11_refocus`).
    pub ime_new: bool,
    /// The size the system gives a window that isn't there.
    #[cfg(test)]
    pub screen_px: Option<(u32, u32)>,
    /// The scale of the screen it would be on.
    #[cfg(test)]
    pub screen_scale: Option<f64>,
}

// Closed windows wait here until the event loop's pass ends (Linux).
// winit 0.30 on Wayland panics (wayland/event_loop/mod.rs:367) when a window
// closed in one pass gets a scale change in that same pass: opening a window
// (a sub-menu as the old one closes) reads the compositor's queue mid-pass.
#[cfg(target_os = "linux")]
thread_local! {
    static CLOSED: std::cell::RefCell<Vec<(Rc<Window>, Option<Surface>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(target_os = "linux")]
impl Drop for Win {
    fn drop(&mut self) {
        if let Some(w) = self.window.take() {
            let s = self.surface.take();
            CLOSED.with(|c| c.borrow_mut().push((w, s)));
        }
    }
}

/// Lets go of windows closed during this pass (call from about_to_wait).
pub fn release_closed() {
    #[cfg(target_os = "linux")]
    drop(CLOSED.with(|c| std::mem::take(&mut *c.borrow_mut())));
}

impl Win {
    pub fn headless() -> Win {
        Win { window: None, surface: None, frame: Frame::new(1, 1), cursor: (0, 0), local: (0.0, 0.0), pos: (0, 0), seen: None, visible: true, occluded: false, dirty: true, refocused: false, ime: false, ime_new: false, shrink: None, #[cfg(test)] screen_px: None, #[cfg(test)] screen_scale: None }
    }

    /// A borderless window `size` logical pixels big at `pos` (desktop units).
    pub fn open(el: Option<&ActiveEventLoop>, title: &str, size: LogicalSize<u32>, pos: (i32, i32), popup: bool) -> Win {
        let mut w = Win::headless();
        w.pos = pos;
        let Some(el) = el else { return w };
        let mut attrs = Window::default_attributes()
            .with_title(gamp_ui::lang::t(title))
            .with_decorations(false)
            .with_resizable(false)
            .with_inner_size(size)
            .with_position(if POINTS { LogicalPosition::new(pos.0, pos.1).into() } else { winit::dpi::Position::from(PhysicalPosition::new(pos.0, pos.1)) })
            // Hidden until shown: a window made visible and hidden straight
            // after can stay on screen on macOS. Menus open at once (on
            // Windows, once their opening animation is off: see below).
            .with_visible(popup && !cfg!(windows));
        w.visible = popup;
        if popup {
            attrs = attrs.with_window_level(WindowLevel::AlwaysOnTop);
            // On X11 a menu goes up past the window manager: one that takes
            // the focus gets it taken back at once (Xfce), and closes.
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                use winit::platform::x11::WindowAttributesExtX11;
                attrs = attrs.with_override_redirect(true);
            }
        } else {
            attrs = attrs.with_window_icon(icon());
        }
        match el.create_window(attrs) {
            Ok(window) => {
                #[cfg(windows)]
                if popup {
                    no_animation(&window);
                    window.set_visible(true);
                }
                let window = Rc::new(window);
                let surface = softbuffer::Context::new(window.clone()).ok().and_then(|ctx| Surface::new(&ctx, window.clone()).ok());
                if let Ok(p) = window.outer_position() {
                    w.pos = desk_pos(p, window.scale_factor());
                }
                #[cfg(target_os = "linux")]
                x11_keep_picture(&window, (0, 0));
                w.window = Some(window);
                w.surface = surface;
            }
            Err(e) => log::warn!("can't open the {title} window: {e}"),
        }
        w
    }

    /// Inner size in physical pixels.
    pub fn inner_px(&self) -> (u32, u32) {
        match &self.window {
            Some(w) => {
                let s = w.inner_size();
                (s.width, s.height)
            }
            #[cfg(test)]
            None if self.screen_px.is_some() => self.screen_px.unwrap_or_default(),
            None => (self.frame.width, self.frame.height),
        }
    }

    /// Desktop units per logical pixel.
    pub fn scale(&self) -> f64 {
        #[cfg(test)]
        if let Some(s) = self.screen_scale {
            return s;
        }
        units(self.window.as_ref().map(|w| w.scale_factor()).unwrap_or(1.0))
    }

    /// Outer size in desktop units.
    pub fn size_px(&self) -> (i32, i32) {
        match &self.window {
            Some(w) => desk_size(w.outer_size(), w.scale_factor()),
            None => (self.frame.width as i32, self.frame.height as i32),
        }
    }

    /// The system moved the window to `p`.
    pub fn moved(&mut self, p: PhysicalPosition<i32>) {
        // Where Windows keeps minimized windows: not a place to come back to.
        if (p.x, p.y) == (-32000, -32000) {
            return;
        }
        let sf = self.window.as_ref().map(|w| w.scale_factor()).unwrap_or(1.0);
        self.pos = desk_pos(p, sf);
        self.seen = Some(self.pos);
    }

    /// Moves the window to (x, y) (desktop units) and makes it `size` big,
    /// at once where the system allows it.
    pub fn move_resize(&mut self, x: i32, y: i32, size: LogicalSize<u32>) {
        #[cfg(target_os = "linux")]
        if let Some(w) = &self.window {
            // Through winit first: it also tells the window manager the new
            // size is allowed (the window isn't freely resizable), which a
            // bare ConfigureWindow would be refused without.
            let _ = w.request_inner_size(size);
            let p = size.to_physical::<u32>(w.scale_factor());
            if x11_move_resize(w, x, y, p.width, p.height).is_some() {
                self.pos = (x, y);
                self.dirty = true;
                return;
            }
        }
        self.set_size(size);
        self.move_to(x, y);
    }

    /// Keeps the picture through size changes, anchored to the corner that
    /// stays still while an edge is dragged (see `x11_keep_picture`).
    pub fn keep_picture(&self, anchor: (i8, i8)) {
        #[cfg(target_os = "linux")]
        if let Some(w) = &self.window {
            x11_keep_picture(w, anchor);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = anchor;
    }

    pub fn set_size(&mut self, size: LogicalSize<u32>) {
        if let Some(w) = &self.window {
            let _ = w.request_inner_size(size);
        }
        self.dirty = true;
    }

    pub fn move_to(&mut self, x: i32, y: i32) {
        self.pos = (x, y);
        if let Some(w) = &self.window {
            if POINTS {
                w.set_outer_position(LogicalPosition::new(x, y));
            } else {
                w.set_outer_position(PhysicalPosition::new(x, y));
            }
        }
    }

    pub fn show(&mut self, on: bool) {
        self.visible = on;
        // Shown again: draw, and let the system say if it's covered.
        self.occluded = false;
        if let Some(w) = &self.window {
            w.set_visible(on);
        }
        self.dirty = true;
    }

    pub fn request_redraw(&self) {
        if let Some(w) = &self.window {
            if self.visible {
                w.request_redraw();
            }
        }
    }

    pub fn set_cursor(&mut self, x: f64, y: f64) {
        self.local = (x, y);
        let (ww, wh) = match &self.window {
            Some(w) => {
                let s = w.inner_size();
                (s.width.max(1) as f64, s.height.max(1) as f64)
            }
            None => (self.frame.width as f64, self.frame.height as f64),
        };
        // In layout pixels, however many frame pixels each one has.
        let (lw, lh) = self.frame.layout_size();
        self.cursor = ((x * lw as f64 / ww) as i32, (y * lh as f64 / wh) as i32);
    }

    /// Before a click: where the pointer is in the picture as it is now. One that
    /// rests where the window opens is told once, before anything is drawn, so its
    /// place was worked out for a picture of one pixel. Or Windows never told it.
    pub fn find_pointer(&mut self) {
        #[cfg(windows)]
        if self.local == (0.0, 0.0) {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn GetCursorPos(point: *mut [i32; 2]) -> i32;
            }
            let mut p = [0i32; 2];
            let Some(Ok(at)) = self.window.as_ref().map(|w| w.inner_position()) else { return };
            // SAFETY: a POINT is two i32s, and `p` outlives the call.
            if unsafe { GetCursorPos(&mut p) } != 0 {
                self.local = ((p[0] - at.x) as f64, (p[1] - at.y) as f64);
            }
        }
        // Tests set `cursor` itself, without a window.
        if self.local != (0.0, 0.0) {
            self.set_cursor(self.local.0, self.local.1);
        }
    }

    /// Pointer position on the screen, desktop units.
    pub fn global_cursor(&self) -> (f64, f64) {
        // On X11, ask the server where the pointer is. Working it out from
        // the window's place and the pointer inside it can't keep up while
        // the window itself is being moved: XWayland reports moves late and
        // the pointer events come measured from wherever the window was,
        // so a drag overshoots, sticks and jumps.
        #[cfg(target_os = "linux")]
        if let Some(p) = self.window.as_ref().and_then(|w| x11_pointer(w)) {
            return p;
        }
        let k = if POINTS { 1.0 / self.window.as_ref().map(|w| w.scale_factor()).unwrap_or(1.0) } else { 1.0 };
        // Elsewhere a move takes effect at once; on Linux (X11) it doesn't,
        // and measuring from where we asked the window to go made every
        // step of a drag overshoot the last, flinging the window about.
        let pos = if cfg!(target_os = "linux") { self.seen.unwrap_or(self.pos) } else { self.pos };
        (pos.0 as f64 + self.local.0 * k, pos.1 as f64 + self.local.1 * k)
    }

    /// Copies the frame to the window, scaled up sharply to fill it.
    pub fn present(&mut self) {
        self.present_with(None);
    }

    /// Like `present`, with full-resolution pixels (a visualizer) laid
    /// over `rect` (frame coordinates), smoothly scaled.
    pub fn present_with(&mut self, overlay: Option<(&[u32], usize, usize, (i32, i32, i32, i32))>) {
        let (Some(window), Some(surface)) = (&self.window, self.surface.as_mut()) else {
            self.dirty = false;
            return;
        };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        if surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = surface.buffer_mut() else { return };
        let (fw, fh) = (self.frame.width.max(1), self.frame.height.max(1));
        let (bw, bh) = (size.width, size.height);
        // Where an overlay goes, in window pixels; the frame isn't drawn there.
        let hole = overlay.as_ref().map(|(_, _, _, (rx, ry, rw, rh))| {
            let (sx, sy) = (bw as f32 / fw as f32, bh as f32 / fh as f32);
            ((*rx as f32 * sx) as i32, (*ry as f32 * sy) as i32, (*rw as f32 * sx) as i32, (*rh as f32 * sy) as i32)
        });
        // Each window pixel takes the frame pixels it covers, in proportion:
        // whole-number sizes stay perfectly sharp, and the sizes between
        // (110%, 150%...) get even pixels, with only the edges blended.
        // A frame drawn bigger than the window (150% is drawn at 200%):
        // shrunk by area, which keeps it sharp.
        if overlay.is_none() && fw > bw && fh > bh && self.frame.scale > 1 {
            let r = match self.shrink.take() {
                Some(r) if r.from == (fw, fh) && r.to == (bw, bh) => r,
                _ => gamp_ui::frame::Resampler::new((fw, fh), (bw, bh)),
            };
            let r = self.shrink.insert(r);
            r.run(&self.frame.pixels, &mut buf);
            buf.iter_mut().for_each(|p| *p &= 0x00FF_FFFF);
            let _ = buf.present();
            self.dirty = false;
            self.refocused = false;
            return;
        }
        let cols = taps(bw, fw);
        let rows = taps(bh, fh);
        for (y, &(sy0, sy1, fy)) in rows.iter().enumerate() {
            let y = y as u32;
            let src0 = &self.frame.pixels[sy0 * fw as usize..(sy0 + 1) * fw as usize];
            let src1 = &self.frame.pixels[sy1 * fw as usize..(sy1 + 1) * fw as usize];
            let dst = &mut buf[(y * bw) as usize..((y + 1) * bw) as usize];
            let pixel = |x: usize| {
                let (sx0, sx1, fx) = cols[x];
                let top = if fx == 0 { src0[sx0] } else { blend(src0[sx0], src0[sx1], fx) };
                let px = if fy == 0 { top } else { blend(top, if fx == 0 { src1[sx0] } else { blend(src1[sx0], src1[sx1], fx) }, fy) };
                px & 0x00FF_FFFF
            };
            match hole {
                Some((hx, hy, hw, hh)) if (y as i32) >= hy && (y as i32) < hy + hh => {
                    for x in (0..hx.max(0) as usize).chain(((hx + hw).max(0) as usize).min(bw as usize)..bw as usize) {
                        dst[x] = pixel(x);
                    }
                }
                _ => {
                    for (x, d) in dst.iter_mut().enumerate() {
                        *d = pixel(x);
                    }
                }
            }
        }
        if let (Some((px, ow, oh, _)), Some((x0, y0, pw, ph))) = (overlay, hole) {
            // Bilinear in fixed point, with the column maths done once.
            let xs: Vec<(usize, usize, u32)> = (0..pw.max(0))
                .map(|x| {
                    let u = ((x as f32 + 0.5) * ow as f32 / pw as f32 - 0.5).max(0.0);
                    let ux = (u as usize).min(ow - 1);
                    (ux, (ux + 1).min(ow - 1), (u.fract() * 256.0) as u32)
                })
                .collect();
            for y in 0..ph.max(0) {
                let ty = y0 + y;
                if ty < 0 || ty as u32 >= bh {
                    continue;
                }
                let v = ((y as f32 + 0.5) * oh as f32 / ph as f32 - 0.5).max(0.0);
                let vy = (v as usize).min(oh - 1);
                let vy1 = (vy + 1).min(oh - 1);
                let fy = (v.fract() * 256.0) as u32;
                let (r0, r1) = (&px[vy * ow..vy * ow + ow], &px[vy1 * ow..vy1 * ow + ow]);
                let line = &mut buf[(ty as u32 * bw) as usize..((ty as u32 + 1) * bw) as usize];
                for (x, &(ux, ux1, fx)) in xs.iter().enumerate() {
                    let tx = x0 + x as i32;
                    if tx < 0 || tx as u32 >= bw {
                        continue;
                    }
                    let (a, b, c, d) = (r0[ux], r0[ux1], r1[ux], r1[ux1]);
                    // Two channels at a time (red+blue, then green).
                    let mix = |p: u32, q: u32, f: u32, m: u32| (((p & m) * (256 - f) + (q & m) * f) >> 8) & m;
                    let rb_top = mix(a, b, fx, 0x00FF_00FF);
                    let rb_bot = mix(c, d, fx, 0x00FF_00FF);
                    let g_top = mix(a, b, fx, 0x0000_FF00);
                    let g_bot = mix(c, d, fx, 0x0000_FF00);
                    line[tx as usize] = mix(rb_top, rb_bot, fy, 0x00FF_00FF) | mix(g_top, g_bot, fy, 0x0000_FF00);
                }
            }
        }
        let _ = buf.present();
        self.dirty = false;
        self.refocused = false;
    }
}

/// Puts the window in front of other programs' windows without giving it
/// the keyboard focus (macOS raises only the clicked window of an app;
/// Winamp's windows come forward together).
pub fn order_front(window: &Window, on_top: bool) {
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(h) = window.window_handle() {
            if let RawWindowHandle::AppKit(h) = h.as_raw() {
                // The view belongs to this window and winit keeps it alive;
                // winit calls into AppKit on this (main) thread too.
                let view: &objc2_app_kit::NSView = unsafe { h.ns_view.cast().as_ref() };
                if let Some(w) = view.window() {
                    // Plain orderFront leaves the window behind the other
                    // program's while ours is becoming active; this doesn't.
                    w.orderFrontRegardless();
                }
                return;
            }
        }
    }
    // Elsewhere, moving the window to another level and back brings it to
    // the top of its level.
    let level = if on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal };
    let bump = if on_top { WindowLevel::Normal } else { WindowLevel::AlwaysOnTop };
    window.set_window_level(bump);
    window.set_window_level(level);
}

/// For each of `dst` pixels along one axis, the one or two of `src` pixels
/// it covers and how much of the second (0-256).
fn taps(dst: u32, src: u32) -> Vec<(usize, usize, u32)> {
    let k = src as f64 / dst as f64;
    (0..dst)
        .map(|x| {
            let (a, b) = (x as f64 * k, (x + 1) as f64 * k);
            let i = (a as usize).min(src as usize - 1);
            let edge = (i + 1) as f64;
            if b <= edge + 1e-9 || i + 1 >= src as usize {
                (i, i, 0)
            } else {
                // Sharpened: a pixel mostly over one frame pixel takes just
                // that one; only near-even splits blend (less blur).
                let w = (((b - edge) / (b - a) - 0.5) * 2.0 + 0.5).clamp(0.0, 1.0);
                (i, i + 1, (w * 256.0).round() as u32)
            }
        })
        .collect()
}

/// `p` and `q` mixed, `f`/256 of `q`, two channels at a time.
fn blend(p: u32, q: u32, f: u32) -> u32 {
    let f = f.min(256);
    let mix = |m: u32| (((p & m) as u64 * (256 - f) as u64 + (q & m) as u64 * f as u64) >> 8) as u32 & m;
    mix(0x00FF_00FF) | mix(0x0000_FF00)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pointer_told_before_the_first_picture_is_found_at_the_click() {
        let mut w = Win::headless();
        w.set_cursor(102.0, 14.0);
        w.frame.resize_scaled(275, 116, 2);
        assert_ne!(w.cursor, (51, 7));
        w.find_pointer();
        assert_eq!(w.cursor, (51, 7));
    }

    #[test]
    fn scaling_is_sharp_at_whole_sizes_and_even_between() {
        // 2×: every pixel twice, nothing blended.
        assert!(taps(550, 275).iter().all(|t| t.2 == 0));
        assert_eq!(taps(4, 2), vec![(0, 0, 0), (0, 0, 0), (1, 1, 0), (1, 1, 0)]);
        // 1.5×: two of every three window pixels are pure, one is half and half.
        assert_eq!(taps(3, 2), vec![(0, 0, 0), (0, 1, 128), (1, 1, 0)]);
        // 110%: every frame pixel shows, none is doubled (the old nearest-
        // pixel scaling drew every tenth column twice).
        let t = taps(303, 275);
        let mut cover = vec![0u32; 275];
        for (a, b, f) in t {
            cover[a] += 256 - f;
            cover[b] += f;
        }
        assert!(cover.iter().all(|c| (230..=340).contains(c)), "{cover:?}");
        assert_eq!(blend(0x000000, 0xFFFFFF, 128), 0x7F7F7F);
    }
}

/// Runs `f` with a connection to the X server, its root window and this
/// window's X id; `None` when the window isn't an X11 one (Wayland) or the
/// server can't be reached. One connection per thread, opened on first use.
#[cfg(target_os = "linux")]
fn with_x11<T>(window: &Window, f: impl FnOnce(&x11rb::rust_connection::RustConnection, u32, u32) -> Option<T>) -> Option<T> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::cell::OnceCell;
    use x11rb::connection::Connection;
    use x11rb::rust_connection::RustConnection;

    let id = match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(h) => h.window as u32,
        RawWindowHandle::Xcb(h) => h.window.get(),
        _ => return None,
    };
    thread_local! {
        static X: OnceCell<Option<(RustConnection, u32)>> = const { OnceCell::new() };
    }
    X.with(|x| {
        let (conn, root) = x
            .get_or_init(|| {
                let (conn, screen) = x11rb::connect(None).ok()?;
                let root = conn.setup().roots.get(screen)?.root;
                Some((conn, root))
            })
            .as_ref()?;
        f(conn, *root, id)
    })
}

/// The pointer on the screen (physical pixels, which are desktop units on
/// Linux), straight from the X server.
#[cfg(target_os = "linux")]
fn x11_pointer(window: &Window) -> Option<(f64, f64)> {
    use x11rb::protocol::xproto::ConnectionExt;
    with_x11(window, |conn, root, _| {
        let r = conn.query_pointer(root).ok()?.reply().ok()?;
        Some((r.root_x as f64, r.root_y as f64))
    })
}

/// Lets go of the keyboard focus and takes it back, if the window has it. winit
/// 0.30 makes a new input context when the input method is switched on, and
/// tells the input method about it only when the focus next comes in.
#[cfg(target_os = "linux")]
pub fn x11_refocus(window: &Window) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, InputFocus};
    with_x11(window, |conn, _, id| {
        if conn.get_input_focus().ok()?.reply().ok()?.focus != id {
            return None;
        }
        conn.set_input_focus(InputFocus::PARENT, x11rb::NONE, x11rb::CURRENT_TIME).ok()?;
        conn.set_input_focus(InputFocus::PARENT, id, x11rb::CURRENT_TIME).ok()?;
        conn.flush().ok()
    });
}

/// Moves and resizes the window in one request, so the two can't land
/// apart (which makes a window resized from its left or top edge jump).
#[cfg(target_os = "linux")]
fn x11_move_resize(window: &Window, x: i32, y: i32, w: u32, h: u32) -> Option<()> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt};
    with_x11(window, |conn, _, id| {
        conn.configure_window(id, &ConfigureWindowAux::new().x(x).y(y).width(w).height(h)).ok()?;
        conn.flush().ok()?;
        Some(())
    })
}

/// Keeps the window's picture when it changes size, anchored to the corner
/// that stays still (`anchor`: -1 for an edge being dragged on the left or
/// top), and never clears new parts to black. Otherwise X throws the
/// picture away at every step of a resize and the window blinks black until
/// it is drawn again.
#[cfg(target_os = "linux")]
fn x11_keep_picture(window: &Window, anchor: (i8, i8)) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt, Gravity};
    with_x11(window, |conn, _, xid| {
        let g = match (anchor.0 < 0, anchor.1 < 0) {
            (false, false) => Gravity::NORTH_WEST,
            (true, false) => Gravity::NORTH_EAST,
            (false, true) => Gravity::SOUTH_WEST,
            (true, true) => Gravity::SOUTH_EAST,
        };
        conn.change_window_attributes(xid, &ChangeWindowAttributesAux::new().bit_gravity(g).background_pixmap(x11rb::NONE)).ok()?;
        conn.flush().ok()
    });
}
