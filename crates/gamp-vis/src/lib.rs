// "And God said, Let there be light: and there was light." Genesis 1:3 (KJV)
//! G-Drop: Gamp's MilkDrop-style visualizer, in pure Rust on the CPU,
//! so it runs the same on every machine.
//!
//! Each frame the previous image is pulled through a warp mesh (zoom,
//! rotation, stretch, a slow wobble and drift, per preset and per mesh
//! point), fades a little, and gets waveforms and shapes drawn into it.
//! The result feeds the next frame: trails, tunnels and blooms emerge.
//! Presets are small Rust functions of the music (bass, mids, treble,
//! beats, time).

mod presets;
mod scenes;

pub use presets::PRESETS;
pub use scenes::Scene;

/// What the music is doing, normalised so that "usual" is about 1.0
/// (MilkDrop's convention).
#[derive(Clone, Copy, Debug, Default)]
pub struct Features {
    pub time: f32,
    pub frame: u64,
    pub bass: f32,
    pub mid: f32,
    pub treb: f32,
    /// Smoothed (attenuated) versions.
    pub bass_att: f32,
    pub mid_att: f32,
    pub treb_att: f32,
    pub beat: bool,
    /// Overall loudness, 0..~1.
    pub vol: f32,
    /// A hit in the mids (a snare, a clap), as `beat` is one in the bass.
    pub snare: bool,
    /// 1 at a hit of the bass, the mids or the treble, gone in a moment.
    pub kick: f32,
    pub snap: f32,
    pub hat: f32,
    /// Clocks that the bass and the mids push along: what moves by these moves with the music.
    pub drive: f32,
    pub flow: f32,
}

#[derive(Default)]
struct Listener {
    long: [f32; 3],
    att: [f32; 3],
    last_beat: f32,
    last_hit: [f32; 3],
    env: [f32; 3],
    drive: f32,
    flow: f32,
}

impl Listener {
    fn hear(&mut self, spectrum: &[f32], rate: u32, time: f32, dt: f32) -> ([f32; 3], [f32; 3], bool, f32) {
        let n = spectrum.len().max(1);
        let hz = rate as f32 / 2.0 / n as f32;
        let band = |lo: f32, hi: f32| {
            let (a, b) = ((lo / hz) as usize, ((hi / hz) as usize).min(n));
            spectrum[a.min(b)..b].iter().map(|v| v * v).sum::<f32>().sqrt()
        };
        let raw = [band(20.0, 250.0), band(250.0, 2000.0), band(2000.0, 16000.0)];
        let vol = (raw[0] + raw[1] + raw[2]).min(1.0);
        let mut rel = [0.0; 3];
        for i in 0..3 {
            // A slow average (about 5 s) is "normal" for this song.
            let k_long = 1.0 - (-dt / 5.0).exp();
            self.long[i] += (raw[i] - self.long[i]) * k_long;
            rel[i] = if self.long[i] > 1e-5 { raw[i] / self.long[i] } else { 0.0 };
            let k_att = 1.0 - (-dt / 0.3).exp();
            self.att[i] += (rel[i] - self.att[i]) * k_att;
        }
        let beat = rel[0] > 1.35 * self.att[0].max(0.6) && time - self.last_beat > 0.28;
        if beat {
            self.last_beat = time;
        }
        (rel, self.att, beat, vol)
    }

    /// The hits and clocks, from what was just heard.
    fn follow(&mut self, rel: [f32; 3], beat: bool, time: f32, dt: f32) -> bool {
        let hit = |s: &Self, i: usize, over: f32, gap: f32| rel[i] > over * s.att[i].max(0.5) && time - s.last_hit[i] > gap;
        let (snare, hat) = (hit(self, 1, 1.3, 0.16), hit(self, 2, 1.2, 0.09));
        for (i, (on, gone)) in [(beat, 0.22), (snare, 0.16), (hat, 0.09)].into_iter().enumerate() {
            self.env[i] = if on { 1.0 } else { self.env[i] * (-dt / gone).exp() };
            if on {
                self.last_hit[i] = time;
            }
        }
        self.drive += dt * (0.3 + 0.55 * self.att[0].min(2.0) + 1.9 * self.env[0]);
        self.flow += dt * (0.3 + 0.6 * self.att[1].min(2.0) + 1.5 * self.env[1]);
        snare
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub on: bool,
    pub x: f32,
    pub y: f32,
    pub rad: f32,
    pub sides: u32,
    pub ang: f32,
    pub color: [f32; 3],
    pub alpha: f32,
}

impl Default for Shape {
    fn default() -> Self {
        Shape { on: false, x: 0.5, y: 0.5, rad: 0.1, sides: 32, ang: 0.0, color: [1.0, 1.0, 1.0], alpha: 0.5 }
    }
}

/// Everything a preset sets each frame.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    pub zoom: f32,
    pub zoom_exp: f32,
    pub rot: f32,
    pub warp: f32,
    pub warp_speed: f32,
    pub warp_scale: f32,
    pub cx: f32,
    pub cy: f32,
    pub dx: f32,
    pub dy: f32,
    pub sx: f32,
    pub sy: f32,
    pub decay: f32,
    /// Per-channel multiplier in the feedback (colour drift).
    pub tint: [f32; 3],
    pub wave_mode: u8,
    pub wave: [f32; 3],
    pub wave_alpha: f32,
    pub wave_scale: f32,
    pub wave_x: f32,
    pub wave_y: f32,
    pub wave_thick: bool,
    /// Bar modes (6, 8, 9): above 0, the bars run through this much of the
    /// colour wheel, starting at `wave_hue`, instead of using `wave`.
    pub wave_span: f32,
    pub wave_hue: f32,
    /// Turns of the spiral and helix, petals of the rose, sides of the polygon (modes 10 to 13).
    pub wave_n: f32,
    /// Outer border drawn each frame: size (0..0.1) and colour.
    pub border: f32,
    pub border_color: [f32; 3],
    pub gamma: f32,
    pub invert: bool,
    pub wrap: bool,
    /// Symmetry after drawing: 0 none, 1 left-right, 2 four ways (a
    /// kaleidoscope). It feeds the next frame, so trails turn symmetric too.
    pub mirror: u8,
    pub shapes: [Shape; 2],
    /// A picture of its own over the feedback, and how strongly.
    pub scene: Scene,
    pub scene_alpha: f32,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            zoom: 1.0,
            zoom_exp: 1.0,
            rot: 0.0,
            warp: 1.0,
            warp_speed: 1.0,
            warp_scale: 1.0,
            cx: 0.5,
            cy: 0.5,
            dx: 0.0,
            dy: 0.0,
            sx: 1.0,
            sy: 1.0,
            decay: 0.98,
            tint: [1.0; 3],
            wave_mode: 0,
            wave: [1.0, 1.0, 1.0],
            wave_alpha: 0.8,
            wave_scale: 1.0,
            wave_x: 0.5,
            wave_y: 0.5,
            wave_thick: false,
            wave_span: 0.0,
            wave_hue: 0.0,
            wave_n: 5.0,
            border: 0.0,
            border_color: [0.0; 3],
            gamma: 1.0,
            invert: false,
            wrap: true,
            mirror: 0,
            shapes: [Shape::default(); 2],
            scene: Scene::None,
            scene_alpha: 1.0,
        }
    }
}

/// Per mesh point overrides (x, y in 0..1, rad from centre, ang).
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub zoom: f32,
    pub rot: f32,
    pub dx: f32,
    pub dy: f32,
    pub warp: f32,
}

pub type FrameFn = fn(&Features, &mut Params);
pub type PointFn = fn(&Features, &Params, f32, f32, f32, f32, &mut Point);

pub struct Preset {
    pub name: &'static str,
    pub frame: FrameFn,
    pub point: Option<PointFn>,
}

const GW: usize = 32;
const GH: usize = 24;
/// Seconds a soft change between presets takes.
const BLEND: f32 = 2.5;

pub struct GDrop {
    w: usize,
    h: usize,
    buf: Vec<[f32; 3]>,
    tmp: Vec<[f32; 3]>,
    uv: Vec<(f32, f32)>,
    listener: Listener,
    time: f32,
    frame: u64,
    current: usize,
    previous: Option<(usize, f32)>,
    history: Vec<usize>,
    rng: u64,
    /// Change preset by itself every so often.
    pub auto: bool,
    changed_at: f32,
    pub out: Vec<u32>,
    params: Params,
    stage: scenes::Stage,
}

impl GDrop {
    pub fn new(w: usize, h: usize) -> GDrop {
        let mut g = GDrop {
            w: 0,
            h: 0,
            buf: Vec::new(),
            tmp: Vec::new(),
            uv: vec![(0.0, 0.0); (GW + 1) * (GH + 1)],
            listener: Listener::default(),
            time: 0.0,
            frame: 0,
            current: 0,
            previous: None,
            history: Vec::new(),
            rng: 0x9E37_79B9_7F4A_7C15,
            auto: true,
            changed_at: 0.0,
            out: Vec::new(),
            params: Params::default(),
            stage: Default::default(),
        };
        g.resize(w, h);
        g
    }

    pub fn size(&self) -> (usize, usize) {
        (self.w, self.h)
    }

    pub fn resize(&mut self, w: usize, h: usize) {
        let (w, h) = (w.max(16), h.max(12));
        if (w, h) == (self.w, self.h) {
            return;
        }
        // The picture so far, at the new size: dragged bigger, it goes on.
        let (ow, oh) = (self.w, self.h);
        let from = |x: usize, y: usize| (y * oh / h) * ow + x * ow / w;
        let places: Vec<usize> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| from(x, y)).collect();
        self.buf = places.iter().map(|i| self.buf.get(*i).copied().unwrap_or_default()).collect();
        self.out = places.iter().map(|i| self.out.get(*i).copied().unwrap_or(0xFF00_0000)).collect();
        self.tmp = vec![[0.0; 3]; w * h];
        self.w = w;
        self.h = h;
    }

    pub fn current(&self) -> usize {
        self.current
    }

    pub fn preset_name(&self) -> &'static str {
        PRESETS[self.current].name
    }

    fn rand(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    /// Switches preset; `hard` cuts at once, otherwise it blends.
    pub fn select(&mut self, i: usize, hard: bool) {
        let i = i % PRESETS.len();
        if i == self.current {
            return;
        }
        self.history.push(self.current);
        self.previous = if hard { None } else { Some((self.current, self.time)) };
        self.current = i;
        self.changed_at = self.time;
    }

    pub fn next(&mut self, hard: bool) {
        self.select(self.current + 1, hard);
    }

    pub fn back(&mut self) {
        if let Some(p) = self.history.pop() {
            self.previous = None;
            self.current = p;
            self.changed_at = self.time;
        }
    }

    pub fn random(&mut self, hard: bool) {
        let n = PRESETS.len() as u64;
        let mut i = (self.rand() % n) as usize;
        if i == self.current {
            i = (i + 1) % n as usize;
        }
        self.select(i, hard);
    }

    fn params_for(&self, i: usize, f: &Features) -> Params {
        let mut p = Params::default();
        (PRESETS[i].frame)(f, &mut p);
        p
    }

    /// Where each mesh point pulls its colour from, for preset `pi`.
    fn mesh(&self, pi: usize, f: &Features, p: &Params, out: &mut [(f32, f32)]) {
        let aspect = self.w as f32 / self.h as f32;
        let t = f.time * p.warp_speed;
        let inv = 1.0 / p.warp_scale.max(0.01);
        let fw = [
            11.68 + 4.0 * (t * 1.413 + 10.0).cos(),
            8.77 + 3.0 * (t * 1.113 + 7.0).cos(),
            10.54 + 3.0 * (t * 1.233 + 3.0).cos(),
            11.49 + 4.0 * (t * 0.933 + 5.0).cos(),
        ];
        let point = PRESETS[pi].point;
        for j in 0..=GH {
            for i in 0..=GW {
                let x = i as f32 / GW as f32;
                let y = j as f32 / GH as f32;
                let (xo, yo) = (x * 2.0 - 1.0, y * 2.0 - 1.0);
                let rad = ((xo * aspect).powi(2) + yo * yo).sqrt() / aspect.hypot(1.0) * 2f32.sqrt();
                let ang = yo.atan2(xo * aspect);
                let mut pt = Point { zoom: p.zoom, rot: p.rot, dx: p.dx, dy: p.dy, warp: p.warp };
                if let Some(pf) = point {
                    pf(f, p, x, y, rad, ang, &mut pt);
                }
                // Zoom (stronger towards the edge with zoom_exp), rotate,
                // stretch, wobble, drift.
                let z = pt.zoom.max(0.01).powf(p.zoom_exp.powf(rad * 2.0 - 1.0));
                let (mut u, mut v) = ((x - p.cx) * aspect / z, (y - p.cy) / z);
                let (sn, cs) = pt.rot.sin_cos();
                (u, v) = (u * cs - v * sn, u * sn + v * cs);
                u /= p.sx;
                v /= p.sy;
                let wa = pt.warp * 0.0035;
                u += wa * (t * 0.333 + inv * (xo * fw[0] - yo * fw[3])).sin();
                v += wa * (t * 0.375 - inv * (xo * fw[2] + yo * fw[1])).cos();
                u += wa * (t * 0.753 - inv * (xo * fw[1] - yo * fw[2])).cos();
                v += wa * (t * 0.825 + inv * (xo * fw[0] + yo * fw[3])).sin();
                out[j * (GW + 1) + i] = (u / aspect + p.cx - pt.dx, v + p.cy - pt.dy);
            }
        }
    }

    /// Open for days, an f32 clock grows too coarse for a frame's step, and stops.
    /// It goes back by whole turns (of 0.01 too), so what swings by it swings on.
    fn wind_back(&mut self) {
        const TURNS: f32 = std::f32::consts::TAU * 1000.0;
        if self.time > TURNS {
            self.time -= TURNS;
            self.changed_at -= TURNS;
            self.listener.last_beat -= TURNS;
            self.listener.last_hit.iter_mut().for_each(|t| *t -= TURNS);
            if let Some((_, start)) = &mut self.previous {
                *start -= TURNS;
            }
        }
        for clock in [&mut self.listener.drive, &mut self.listener.flow] {
            if *clock > TURNS {
                *clock -= TURNS;
            }
        }
    }

    /// One frame from the latest samples (`wave`, mono) and spectrum
    /// (magnitudes up to half of `rate`). `dt` is seconds since the last.
    pub fn render(&mut self, wave: &[f32], spectrum: &[f32], rate: u32, dt: f32) -> &[u32] {
        let dt = dt.clamp(0.0, 0.2);
        // (A damaged float file in the browser: a level of 1e30 draws a line as long.)
        let sane = |v: &[f32]| v.iter().map(|x| if x.is_finite() { x.clamp(-16.0, 16.0) } else { 0.0 }).collect::<Vec<_>>();
        let (wave, spectrum) = (&sane(wave)[..], &sane(spectrum)[..]);
        self.time += dt;
        self.frame += 1;
        self.wind_back();
        let (rel, att, beat, vol) = self.listener.hear(spectrum, rate, self.time, dt);
        let snare = self.listener.follow(rel, beat, self.time, dt);
        let [kick, snap, hat] = self.listener.env;
        let (drive, flow) = (self.listener.drive, self.listener.flow);
        let f = Features { time: self.time, frame: self.frame, bass: rel[0], mid: rel[1], treb: rel[2], bass_att: att[0], mid_att: att[1], treb_att: att[2], beat, vol, snare, kick, snap, hat, drive, flow };
        // Change by itself every 20-40 s, preferably on a beat.
        if self.auto && self.time - self.changed_at > 20.0 && (beat || self.time - self.changed_at > 40.0) {
            self.random(false);
        }
        let p = self.params_for(self.current, &f);
        let mut uv = std::mem::take(&mut self.uv);
        self.mesh(self.current, &f, &p, &mut uv);
        // A soft change: blend the old preset's mesh and look in.
        let mut blend = 1.0;
        if let Some((prev, start)) = self.previous {
            blend = ((self.time - start) / BLEND).clamp(0.0, 1.0);
            if blend >= 1.0 {
                self.previous = None;
            } else {
                let pp = self.params_for(prev, &f);
                let mut old = vec![(0.0, 0.0); uv.len()];
                self.mesh(prev, &f, &pp, &mut old);
                let s = blend * blend * (3.0 - 2.0 * blend);
                for (a, b) in uv.iter_mut().zip(&old) {
                    a.0 = b.0 + (a.0 - b.0) * s;
                    a.1 = b.1 + (a.1 - b.1) * s;
                }
                self.params = lerp_params(&pp, &p, s);
            }
        }
        if self.previous.is_none() {
            self.params = p;
        }
        let p = self.params;
        self.warp(&uv, &p);
        self.uv = uv;
        self.draw_border(&p);
        for s in p.shapes {
            if s.on {
                self.draw_shape(&s);
            }
        }
        self.draw_wave(wave, spectrum, &p);
        let mut stage = std::mem::take(&mut self.stage);
        let mut cv = scenes::Canvas { buf: &mut self.buf, w: self.w, h: self.h };
        stage.draw(p.scene, &f, dt, p.scene_alpha, &|b, bars| band(spectrum, b, bars), &mut cv);
        self.stage = stage;
        self.mirror(p.mirror);
        let _ = blend;
        self.present(&p);
        &self.out
    }

    /// The feedback: each pixel pulls from where the mesh says, fading.
    fn warp(&mut self, uv: &[(f32, f32)], p: &Params) {
        let (w, h) = (self.w, self.h);
        let decay = [p.decay * p.tint[0], p.decay * p.tint[1], p.decay * p.tint[2]];
        let cols: Vec<(usize, f32)> = (0..w)
            .map(|x| {
                let gx = x as f32 / (w - 1).max(1) as f32 * GW as f32;
                let i = (gx as usize).min(GW - 1);
                (i, gx - i as f32)
            })
            .collect();
        for y in 0..h {
            let gy = y as f32 / (h - 1).max(1) as f32 * GH as f32;
            let j = (gy as usize).min(GH - 1);
            let fy = gy - j as f32;
            for (x, &(i, fx)) in cols.iter().enumerate() {
                let a = uv[j * (GW + 1) + i];
                let b = uv[j * (GW + 1) + i + 1];
                let c = uv[(j + 1) * (GW + 1) + i];
                let d = uv[(j + 1) * (GW + 1) + i + 1];
                let u = (a.0 + (b.0 - a.0) * fx) * (1.0 - fy) + (c.0 + (d.0 - c.0) * fx) * fy;
                let v = (a.1 + (b.1 - a.1) * fx) * (1.0 - fy) + (c.1 + (d.1 - c.1) * fx) * fy;
                let px = self.sample(u * w as f32 - 0.5, v * h as f32 - 0.5, p.wrap);
                self.tmp[y * w + x] = [px[0] * decay[0], px[1] * decay[1], px[2] * decay[2]];
            }
        }
        std::mem::swap(&mut self.buf, &mut self.tmp);
    }

    #[inline]
    fn sample(&self, x: f32, y: f32, wrap: bool) -> [f32; 3] {
        let (w, h) = (self.w as i32, self.h as i32);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        // Two wraps (or clamps) per pixel, not eight: it's the hottest loop.
        let (xi, yi) = (x0 as i32, y0 as i32);
        let (xa, xb, ya, yb) = if wrap {
            let (xa, ya) = (xi.rem_euclid(w), yi.rem_euclid(h));
            (xa, if xa + 1 == w { 0 } else { xa + 1 }, ya, if ya + 1 == h { 0 } else { ya + 1 })
        } else {
            (xi.clamp(0, w - 1), (xi + 1).clamp(0, w - 1), yi.clamp(0, h - 1), (yi + 1).clamp(0, h - 1))
        };
        let (ra, rb) = ((ya * w) as usize, (yb * w) as usize);
        let (a, b, c, d) = (self.buf[ra + xa as usize], self.buf[ra + xb as usize], self.buf[rb + xa as usize], self.buf[rb + xb as usize]);
        let mut o = [0.0; 3];
        for k in 0..3 {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bot = c[k] + (d[k] - c[k]) * fx;
            o[k] = top + (bot - top) * fy;
        }
        o
    }

    fn add(&mut self, x: i32, y: i32, c: [f32; 3], a: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let px = &mut self.buf[y as usize * self.w + x as usize];
        for k in 0..3 {
            px[k] = (px[k] + c[k] * a).min(1.5);
        }
    }

    /// An anti-aliased-ish line (with a soft second pixel when thick).
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: [f32; 3], a: f32, thick: bool) {
        let steps = ((x1 - x0).abs().max((y1 - y0).abs()) as usize).max(1);
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let (x, y) = (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
            let (xi, yi) = (x.round() as i32, y.round() as i32);
            self.add(xi, yi, c, a);
            if thick {
                self.add(xi + 1, yi, c, a * 0.5);
                self.add(xi, yi + 1, c, a * 0.5);
            }
        }
    }

    fn draw_wave(&mut self, wave: &[f32], spectrum: &[f32], p: &Params) {
        if wave.is_empty() || p.wave_alpha <= 0.0 {
            return;
        }
        let (w, h) = (self.w as f32, self.h as f32);
        let (cx, cy) = (p.wave_x * w, (1.0 - p.wave_y) * h);
        let n = 128usize;
        let samp = |i: usize| wave[i * wave.len() / n].clamp(-1.0, 1.0) * p.wave_scale;
        let c = p.wave;
        let a = p.wave_alpha;
        // Bar modes: log-spaced bands, so the bass doesn't fill half of them.
        let band = |b: usize, bars: usize| band(spectrum, b, bars) * p.wave_scale;
        let shade = |b: usize, bars: usize| if p.wave_span > 0.0 { hue(p.wave_hue + p.wave_span * b as f32 / bars as f32) } else { c };
        let pts: Vec<(f32, f32)> = match p.wave_mode {
            // A circle that breathes with the waveform.
            0 => (0..=n)
                .map(|i| {
                    let ang = i as f32 / n as f32 * std::f32::consts::TAU;
                    let r = h * (0.25 + 0.12 * samp(i % n));
                    (cx + r * ang.cos(), cy + r * ang.sin())
                })
                .collect(),
            // A horizontal oscilloscope.
            1 => (0..n).map(|i| (i as f32 / (n - 1) as f32 * w, cy + samp(i) * h * 0.3)).collect(),
            // Spectrum mirrored from the centre line.
            2 => {
                let m = spectrum.len().min(n).max(1);
                let mut v: Vec<(f32, f32)> = (0..m).map(|i| (cx + i as f32 / m as f32 * w * 0.5, cy - spectrum[i].sqrt() * h * 0.9 * p.wave_scale)).collect();
                let mirror: Vec<(f32, f32)> = v.iter().rev().map(|(x, y)| (2.0 * cx - x, *y)).collect();
                let mut out = mirror;
                out.append(&mut v);
                out
            }
            // Dots: each sample against the next (a Lissajous cloud).
            3 => {
                for i in 0..n - 4 {
                    let (x, y) = (cx + samp(i) * h * 0.4, cy + samp(i + 3) * h * 0.4);
                    self.add(x as i32, y as i32, c, a);
                    self.add(x as i32 + 1, y as i32, c, a * 0.5);
                }
                Vec::new()
            }
            // A vertical oscilloscope.
            4 => (0..n).map(|i| (cx + samp(i) * w * 0.25, i as f32 / (n - 1) as f32 * h)).collect(),
            // Spectrum bars standing on the wave line (like Winamp's analyzer).
            6 => {
                let bars = 32usize;
                let bw = w / bars as f32;
                for b in 0..bars {
                    let top = cy - (band(b, bars) * h * 0.8).min(cy);
                    let x0 = b as f32 * bw;
                    for x in x0 as i32..(x0 + bw * 0.75) as i32 {
                        self.line(x as f32, cy, x as f32, top, shade(b, bars), a, false);
                    }
                }
                Vec::new()
            }
            // A ring of bars: bass at the top, the same on both sides.
            8 => {
                let bars = 40usize;
                let r0 = h * 0.2;
                let step = std::f32::consts::PI / bars as f32;
                for b in 0..bars {
                    let r1 = r0 + 2.0 + band(b, bars) * h * 0.28;
                    for side in [-1.0f32, 1.0] {
                        // Three strokes to a bar, so it has some width.
                        for k in [0.25f32, 0.5, 0.75] {
                            let (s, co) = (side * (b as f32 + k) * step - std::f32::consts::FRAC_PI_2).sin_cos();
                            self.line(cx + r0 * co, cy + r0 * s, cx + r1 * co, cy + r1 * s, shade(b, bars), a, true);
                        }
                    }
                }
                Vec::new()
            }
            // Bars growing both ways from the wave line.
            9 => {
                let bars = 48usize;
                let bw = w / bars as f32;
                for b in 0..bars {
                    let v = 1.0 + band(b, bars) * h * 0.45;
                    let x0 = b as f32 * bw;
                    for x in x0 as i32..(x0 + bw * 0.7).ceil() as i32 {
                        self.line(x as f32, cy - v, x as f32, cy + v, shade(b, bars), a, false);
                    }
                }
                Vec::new()
            }
            // A sunburst: the spectrum as rays around a circle.
            7 => {
                let m = spectrum.len().min(n).max(1);
                let r0 = h * 0.12;
                for i in 0..m * 2 {
                    let k = if i < m { i } else { 2 * m - 1 - i };
                    let ang = i as f32 / (m * 2) as f32 * std::f32::consts::TAU;
                    let r1 = r0 + spectrum[k].sqrt() * h * 0.45 * p.wave_scale;
                    let (s, co) = ang.sin_cos();
                    self.line(cx + r0 * co, cy + r0 * s, cx + r1 * co, cy + r1 * s, c, a, p.wave_thick);
                }
                Vec::new()
            }
            // A spiral, turning, that the waveform shakes.
            10 => (0..=n * 2)
                .map(|i| {
                    let k = i as f32 / (n * 2) as f32;
                    let ang = k * std::f32::consts::TAU * p.wave_n + self.time * 0.3;
                    let r = h * (0.46 * k + 0.05 * samp(i % n));
                    (cx + r * ang.cos(), cy + r * ang.sin())
                })
                .collect(),
            // A double helix with rungs, coloured along its length.
            11 => {
                let mut last = None;
                for i in 0..=n {
                    let k = i as f32 / n as f32;
                    let y = (k * std::f32::consts::TAU * p.wave_n + self.time * 2.0).sin() * h * 0.2 + samp(i % n) * h * 0.06;
                    let (x, ya, yb, col) = (k * w, cy + y, cy - y, shade(i, n));
                    if let Some((lx, la, lb)) = last {
                        self.line(lx, la, x, ya, col, a, true);
                        self.line(lx, lb, x, yb, col, a, true);
                    }
                    if i % 5 == 0 {
                        self.line(x, ya, x, yb, col, a * 0.35, false);
                    }
                    last = Some((x, ya, yb));
                }
                Vec::new()
            }
            // A rose: petals that swell with the waveform.
            12 => (0..=360)
                .map(|i| {
                    let ang = i as f32 / 360.0 * std::f32::consts::TAU;
                    let r = h * (0.38 * (p.wave_n * ang).cos() + 0.06 * samp(i % n));
                    let turn = ang + self.time * 0.2;
                    (cx + r * turn.cos(), cy + r * turn.sin())
                })
                .collect(),
            // Two nested polygons, turning against each other.
            13 => {
                let sides = p.wave_n.round().max(3.0);
                let sector = std::f32::consts::TAU / sides;
                for (size, turn) in [(0.4, 0.4f32), (0.22, -0.6)] {
                    let at = |i: usize| {
                        let ang = i as f32 / n as f32 * std::f32::consts::TAU;
                        let edge = (sector / 2.0).cos() / (ang.rem_euclid(sector) - sector / 2.0).cos();
                        let (s, co) = (ang + self.time * turn).sin_cos();
                        let r = h * (size * edge + 0.06 * samp(i % n));
                        (cx + r * co, cy + r * s)
                    };
                    let pts: Vec<_> = (0..=n).map(at).collect();
                    for (i, q) in pts.windows(2).enumerate() {
                        self.line(q[0].0, q[0].1, q[1].0, q[1].1, shade(i, n), a, p.wave_thick);
                    }
                }
                Vec::new()
            }
            // A fountain: sparks thrown up as high as their band is loud.
            14 => {
                let sparks = 72usize;
                for s in 0..sparks {
                    let t = self.time * 0.55 + noise(s as f32, 0.0);
                    let (life, go) = (t.fract(), t.floor());
                    let up = h * (1.25 + 0.5 * noise(s as f32, go + 1.0) + band(s % 16, 16).min(1.0) * 0.6);
                    let x = cx + (noise(s as f32, go + 2.0) - 0.5) * w * 0.9 * life;
                    let y = cy - up * life + h * 1.2 * life * life;
                    let (col, fade) = (shade(s, sparks), a * (1.0 - life));
                    self.line(x, y, x + 1.0, y, col, fade, true);
                }
                Vec::new()
            }
            // Rain: streaks as long as their band is loud.
            15 => {
                let drops = 56usize;
                for d in 0..drops {
                    let t = self.time * (0.2 + 0.4 * noise(d as f32, 0.0)) + noise(d as f32, 1.0);
                    let x = ((d as f32 + noise(d as f32, t.floor() + 2.0)) / drops as f32 * w).floor();
                    let len = h * (0.05 + band(d % 28, 28).min(1.0) * 0.3);
                    let y = t.fract() * (h + len);
                    self.line(x, y - len, x, y, shade(d, drops), a * 0.5, false);
                    self.line(x, y - 2.0, x, y, [1.0; 3], a, false);
                }
                Vec::new()
            }
            // Two mirrored scopes (a butterfly).
            _ => {
                let one: Vec<(f32, f32)> = (0..n).map(|i| (i as f32 / (n - 1) as f32 * w, cy + samp(i).abs() * h * 0.35)).collect();
                for win in one.windows(2) {
                    let (a0, b0) = (win[0], win[1]);
                    self.line(a0.0, 2.0 * cy - a0.1, b0.0, 2.0 * cy - b0.1, c, a, p.wave_thick);
                }
                one
            }
        };
        for win in pts.windows(2) {
            self.line(win[0].0, win[0].1, win[1].0, win[1].1, c, a, p.wave_thick);
        }
    }

    fn draw_shape(&mut self, s: &Shape) {
        let (w, h) = (self.w as f32, self.h as f32);
        let (cx, cy) = (s.x * w, (1.0 - s.y) * h);
        let r = s.rad * h;
        let x0 = (cx - r).floor().max(0.0) as i32;
        let x1 = (cx + r).ceil().min(w - 1.0) as i32;
        let y0 = (cy - r).floor().max(0.0) as i32;
        let y1 = (cy + r).ceil().min(h - 1.0) as i32;
        let sides = s.sides.max(3) as f32;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                let d = dx.hypot(dy);
                // Polygon edge: distance to the nearest side.
                let a = dy.atan2(dx) - s.ang;
                let sector = std::f32::consts::TAU / sides;
                let edge = r * (std::f32::consts::PI / sides).cos() / ((a.rem_euclid(sector) - sector / 2.0).cos());
                if d < edge {
                    let fall = 1.0 - d / edge;
                    self.add(x, y, s.color, s.alpha * fall);
                }
            }
        }
    }

    fn mirror(&mut self, mode: u8) {
        let (w, h) = (self.w, self.h);
        if mode >= 1 {
            for y in 0..h {
                for x in w / 2..w {
                    self.buf[y * w + x] = self.buf[y * w + (w - 1 - x)];
                }
            }
        }
        if mode >= 2 {
            for y in h / 2..h {
                for x in 0..w {
                    self.buf[y * w + x] = self.buf[(h - 1 - y) * w + x];
                }
            }
        }
    }

    fn draw_border(&mut self, p: &Params) {
        if p.border <= 0.0 {
            return;
        }
        let (w, h) = (self.w as i32, self.h as i32);
        let b = ((p.border * h as f32) as i32).max(1);
        for y in 0..h {
            for x in 0..w {
                if x < b || y < b || x >= w - b || y >= h - b {
                    self.buf[(y * w + x) as usize] = p.border_color;
                }
            }
        }
    }

    fn present(&mut self, p: &Params) {
        let g = 1.0 / p.gamma.max(0.1);
        // The brightness curve, worked out once a frame, not for every point.
        let curve: Vec<f32> = if g != 1.0 { (0..=1024).map(|i| (i as f32 / 1024.0).powf(g)).collect() } else { Vec::new() };
        for (o, px) in self.out.iter_mut().zip(&self.buf) {
            let mut c = [0u32; 3];
            for k in 0..3 {
                let mut v = px[k].clamp(0.0, 1.0);
                if g != 1.0 {
                    v = curve[(v * 1024.0 + 0.5) as usize];
                }
                if p.invert {
                    v = 1.0 - v;
                }
                c[k] = (v * 255.0) as u32;
            }
            *o = 0xFF00_0000 | c[0] << 16 | c[1] << 8 | c[2];
        }
    }
}

/// How loud band `b` of `bars` is, low to high.
fn band(spectrum: &[f32], b: usize, bars: usize) -> f32 {
    let m = spectrum.len().max(1);
    let (lo, hi) = ((m as f32).powf(b as f32 / bars as f32) as usize, (m as f32).powf((b + 1) as f32 / bars as f32) as usize);
    spectrum.get(lo.min(m - 1)..hi.clamp(lo + 1, m)).unwrap_or(&[]).iter().fold(0.0f32, |a, s| a.max(*s)).sqrt()
}

/// The same "random" number (0..1) every time for the same two.
fn noise(a: f32, b: f32) -> f32 {
    ((a * 12.9898 + b * 78.233).sin() * 43758.547).rem_euclid(1.0)
}

/// A colour off the wheel (0..1 goes once round).
pub(crate) fn hue(h: f32) -> [f32; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let x = 1.0 - ((h % 2.0) - 1.0).abs();
    match h as u32 {
        0 => [1.0, x, 0.0],
        1 => [x, 1.0, 0.0],
        2 => [0.0, 1.0, x],
        3 => [0.0, x, 1.0],
        4 => [x, 0.0, 1.0],
        _ => [1.0, 0.0, x],
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

/// Numbers blend; switches flip half-way.
fn lerp_params(a: &Params, b: &Params, t: f32) -> Params {
    let mut o = if t < 0.5 { *a } else { *b };
    o.decay = lerp(a.decay, b.decay, t);
    o.tint = lerp3(a.tint, b.tint, t);
    o.wave = lerp3(a.wave, b.wave, t);
    o.wave_alpha = lerp(a.wave_alpha, b.wave_alpha, t);
    o.wave_scale = lerp(a.wave_scale, b.wave_scale, t);
    o.border = lerp(a.border, b.border, t);
    o.border_color = lerp3(a.border_color, b.border_color, t);
    o.gamma = lerp(a.gamma, b.gamma, t);
    // One picture goes, then the other comes.
    if a.scene != b.scene {
        o.scene_alpha *= (t * 2.0 - 1.0).abs();
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn music(t: f32) -> (Vec<f32>, Vec<f32>) {
        let wave: Vec<f32> = (0..512).map(|i| ((i as f32 * 0.07 + t * 10.0).sin() * 0.6)).collect();
        let mut spec = vec![0.01; 256];
        // A kick every half second.
        if (t * 2.0).fract() < 0.1 {
            spec[2] = 0.8;
            spec[3] = 0.6;
        }
        spec[40] = 0.2;
        (wave, spec)
    }

    #[test]
    fn every_preset_renders_something() {
        for (i, p) in PRESETS.iter().enumerate() {
            let mut g = GDrop::new(96, 72);
            g.auto = false;
            g.select(i, true);
            let mut lit = 0;
            for f in 0..90 {
                let (w, s) = music(f as f32 / 30.0);
                let out = g.render(&w, &s, 44100, 1.0 / 30.0);
                lit = out.iter().filter(|p| [**p >> 16, **p >> 8, **p].iter().any(|c| c & 0xFF > 16)).count();
            }
            assert!(lit > 96 * 72 / 50, "preset {} ({}) is too dark: {lit}", i, p.name);
            assert!(g.out.iter().all(|p| p >> 24 == 0xFF));
        }
    }

    /// The big scenes answer to a hit in the bass, the mids and the treble, each on its own.
    #[test]
    fn scenes_follow_the_music() {
        let play = |i: usize, band: Option<std::ops::Range<usize>>| {
            let mut g = GDrop::new(96, 72);
            g.auto = false;
            g.select(i, true);
            let wave = vec![0.0; 512];
            for n in 0..100 {
                let mut spec = vec![0.02f32; 512];
                if let Some(b) = band.clone().filter(|_| n >= 90) {
                    spec[b].fill(0.6);
                }
                g.render(&wave, &spec, 48000, 1.0 / 30.0);
            }
            g.out.clone()
        };
        let differ = |a: &[u32], b: &[u32]| {
            let d = |a: u32, b: u32| [16, 8, 0].iter().map(|s| ((a >> s & 0xFF) as i32 - (b >> s & 0xFF) as i32).abs()).sum::<i32>();
            a.iter().zip(b).filter(|(a, b)| d(**a, **b) > 24).count()
        };
        let scene = |p: &Preset| {
            let mut params = Params::default();
            (p.frame)(&Features::default(), &mut params);
            params.scene != Scene::None
        };
        let scenes: Vec<usize> = (0..PRESETS.len()).filter(|&i| scene(&PRESETS[i])).collect();
        assert_eq!(scenes.len(), 11);
        let dull: Vec<String> = std::thread::scope(|s| {
            let jobs: Vec<_> = (scenes.iter())
                .map(|&i| {
                    s.spawn(move || {
                        let still = play(i, None);
                        let bands = [("bass", 1..5), ("mids", 8..40), ("treble", 60..300)];
                        bands.map(|(what, band)| (what, differ(&still, &play(i, Some(band))))).into_iter().filter(|(_, n)| *n <= 40).map(|(what, n)| format!("{}: the {what} change {n} points", PRESETS[i].name)).collect::<Vec<_>>()
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
        });
        assert!(dull.is_empty(), "{dull:#?}");
    }

    #[test]
    fn names_are_different() {
        let names: std::collections::HashSet<_> = PRESETS.iter().map(|p| p.name).collect();
        assert_eq!(names.len(), PRESETS.len());
    }

    #[test]
    fn presets_change_softly_and_back() {
        let mut g = GDrop::new(64, 48);
        g.auto = false;
        let first = g.preset_name();
        g.next(false);
        assert_ne!(g.preset_name(), first);
        g.back();
        assert_eq!(g.preset_name(), first);
        for f in 0..10 {
            let (w, s) = music(f as f32 / 30.0);
            g.render(&w, &s, 44100, 1.0 / 30.0);
        }
        g.resize(128, 96);
        assert_eq!(g.out.len(), 128 * 96);
    }

    #[test]
    fn a_level_far_over_full_scale_does_not_hang() {
        let mut g = GDrop::new(320, 240);
        g.auto = false;
        let t = std::time::Instant::now();
        for i in 0..PRESETS.len() {
            g.select(i, true);
            g.render(&[1e30; 512], &[f32::NAN; 512], 48000, 0.016);
            g.render(&[f32::INFINITY; 512], &[1e30; 512], 48000, 0.016);
        }
        assert!(t.elapsed().as_secs() < 30, "{:?}", t.elapsed());
    }

    /// Left open for days, presets still change and the clock stays fine enough for a frame's step.
    #[test]
    fn the_clock_never_grows_coarse() {
        let mut g = GDrop::new(16, 12);
        (g.time, g.changed_at, g.listener.drive) = (6280.0, 6270.0, 6283.0);
        let (mut changes, mut before) = (0, g.current);
        for _ in 0..60 * 60 {
            g.render(&[0.0; 512], &[0.0; 512], 48000, 1.0 / 60.0);
            changes += u32::from(g.current != before);
            before = g.current;
        }
        assert!((g.time - (6340.0 - std::f32::consts::TAU * 1000.0)).abs() < 0.1, "{}", g.time);
        assert_eq!(changes, 1, "once in a minute without a beat");
    }
}
