//! The big pictures: tunnels, fractals, liquids, fireworks, computed fresh
//! each frame and laid over the feedback, so they leave trails. Bass, mids
//! and treble each move something of their own: a hit of the bass drives,
//! a snare snaps, the hi-hats sparkle.

use std::f32::consts::{PI, TAU};

use crate::{Features, noise};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scene {
    None,
    Tunnel,
    ThirdEye,
    Liquid,
    Julia,
    Cymatics,
    Eyes,
    Storm,
    Vortex,
    Fireworks,
    /// Falling writing; 0: green, else that much of the colour wheel.
    Rain(f32),
}

#[derive(Clone, Copy)]
struct Spark {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    /// Seconds left, and how many it began with.
    life: f32,
    of: f32,
    hue: f32,
    /// Crackles white in the treble as it dies.
    crackle: bool,
}

/// What moves from frame to frame.
#[derive(Default)]
pub struct Stage {
    sparks: Vec<Spark>,
    stars: Vec<[f32; 4]>,
    bolts: Vec<(Vec<(f32, f32)>, f32)>,
    /// How far each column of the rain has fallen, in rows.
    drops: Vec<f32>,
    small: Vec<[f32; 3]>,
    n: f32,
}

type Rgb = [f32; 3];

/// Sets of colours that go together, each five around a circle.
const MOODS: [[Rgb; 5]; 6] = [
    [[0.05, 0.02, 0.2], [0.55, 0.05, 0.85], [1.0, 0.12, 0.55], [1.0, 0.6, 0.15], [0.35, 0.05, 0.5]],
    [[0.0, 0.05, 0.18], [0.0, 0.55, 0.9], [0.2, 1.0, 0.85], [0.95, 0.35, 0.95], [0.3, 0.1, 0.7]],
    [[0.15, 0.0, 0.05], [0.9, 0.1, 0.1], [1.0, 0.55, 0.0], [1.0, 0.95, 0.45], [0.6, 0.05, 0.4]],
    [[0.02, 0.1, 0.12], [0.1, 0.85, 0.55], [0.85, 1.0, 0.25], [1.0, 0.35, 0.5], [0.25, 0.1, 0.65]],
    [[0.03, 0.03, 0.15], [0.15, 0.3, 1.0], [0.75, 0.3, 1.0], [1.0, 0.55, 0.75], [0.1, 0.75, 0.95]],
    [[0.12, 0.02, 0.15], [1.0, 0.2, 0.75], [0.3, 0.95, 1.0], [1.0, 0.9, 0.3], [0.45, 0.15, 0.95]],
];

/// The colours of the moment, smooth all around: one set slowly turns into the next.
fn palette(time: f32) -> [Rgb; 256] {
    let t = time / 14.0;
    let (a, b) = (MOODS[t as usize % MOODS.len()], MOODS[(t as usize + 1) % MOODS.len()]);
    let mix = smooth(0.55, 1.0, t.fract());
    std::array::from_fn(|i| {
        let x = i as f32 / 256.0 * 5.0;
        let (j, f) = (x as usize, smooth(0.0, 1.0, x.fract()));
        std::array::from_fn(|k| {
            let at = |m: &[Rgb; 5]| m[j][k] + (m[(j + 1) % 5][k] - m[j][k]) * f;
            at(&a) + (at(&b) - at(&a)) * mix
        })
    })
}

fn pick(lut: &[Rgb; 256], t: f32) -> Rgb {
    lut[(t.rem_euclid(1.0) * 256.0) as usize & 255]
}

fn scale(c: Rgb, k: f32) -> Rgb {
    [c[0] * k, c[1] * k, c[2] * k]
}

fn glow(c: Rgb, k: f32) -> Rgb {
    [c[0] + k, c[1] + k, c[2] + k]
}

/// 0..1, soft at both ends.
fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One point of a scene. `x`, `y`: from the middle, 1 is half the height.
fn point(s: Scene, f: &Features, lut: &[Rgb; 256], x: f32, y: f32) -> Rgb {
    let r = x.hypot(y).max(0.004);
    match s {
        // Flying down a pipe of melting tiles. The bass is the throttle, each
        // kick sends a ring of light out, the hi-hats light single tiles.
        Scene::Tunnel => {
            let z = 0.75 / r + f.drive * 1.6;
            let a = y.atan2(x) / PI * 4.0 + 0.8 * (z * 0.45 + f.time * 0.2).sin() + f.flow * 0.25;
            let tiles = (z * PI).sin() * (a * PI).sin();
            let melt = (z * 1.7 + a * PI / 2.0 + f.flow).sin() * 0.5;
            let v = tiles + melt;
            let fog = smooth(0.03, 0.75, r);
            let cell = noise(z.floor(), a.rem_euclid(8.0).floor());
            let lamp = if cell > 0.86 { f.hat * (1.0 - (tiles.abs() - 1.0).abs()) } else { 0.0 };
            // (Where the light of the last kick is by now.)
            let ring = (-((r - (1.0 - f.kick) * 1.9) * 7.0).powi(2)).exp() * f.kick;
            let edge = 1.0 - smooth(0.0, 0.22, tiles.abs());
            glow(scale(pick(lut, v * 0.22 + z * 0.06), fog * (0.25 + 0.75 * v.abs()) + ring), lamp * 0.8 + edge * fog * 0.22 * f.treb_att.min(2.0))
        }
        // A kaleidoscope folded into itself, with an eye that opens to the bass.
        Scene::ThirdEye => {
            let sector = PI / 6.0;
            let a = ((y.atan2(x) + f.flow * 0.15).rem_euclid(2.0 * sector) - sector).abs();
            let k = 1.25 - 0.22 * f.kick;
            let (mut px, mut py) = (r * a.cos() * k, r * a.sin() * k);
            let (sn, cs) = (0.65 + 0.35 * (f.drive * 0.21).sin()).sin_cos();
            let mut near = 9.0f32;
            for _ in 0..5 {
                (px, py) = (px.abs() * 1.55 - 0.62, py.abs() * 1.55 - 0.34 - 0.1 * (f.flow * 0.4).sin());
                (px, py) = (px * cs - py * sn, px * sn + py * cs);
                near = near.min((px * py).abs() + 0.12 * px.abs());
            }
            let lines = 0.035 / (near + 0.03);
            let pupil = 0.13 + 0.14 * f.kick;
            let iris = smooth(pupil, pupil + 0.03, r) * (1.0 - smooth(pupil + 0.12, pupil + 0.2, r));
            let c = scale(pick(lut, px * 0.09 + r * 0.4 - f.drive * 0.1), (0.18 + lines * (0.7 + 0.5 * f.snap)) * smooth(pupil, pupil + 0.2, r));
            let rays = 0.5 + 0.5 * (y.atan2(x) * 40.0 + (r * 30.0).sin()).sin();
            let e = scale(pick(lut, 0.5 + r - f.drive * 0.05), iris * (0.5 + rays));
            glow([c[0] + e[0], c[1] + e[1], c[2] + e[2]], lines * lines * 0.25 * f.hat)
        }
        // Oil and dye, folding into each other.
        Scene::Liquid => {
            let (mut px, mut py) = (x * 1.6, y * 1.6);
            let push = 0.62 + 0.3 * f.kick;
            for i in 1..6 {
                let n = i as f32;
                px += push / n * (n * 1.35 * py + f.drive * 0.55 + 0.7 * n).sin();
                py += push / n * (n * 1.35 * px + f.flow * 0.45 + 1.3 * n).cos();
            }
            let v = (px * 1.1).sin() + (py * 1.2).cos();
            // The film on top shines where the folds are steep.
            let shine = (1.0 - ((px + py) * 2.4 + f.flow).sin().abs()).powi(4);
            glow(scale(pick(lut, v * 0.2 + f.time * 0.02), 0.45 + 0.4 * (px - py).sin().abs()), shine * (0.15 + 0.55 * f.hat + 0.3 * f.snap))
        }
        // A Julia set that never stops changing its mind.
        Scene::Julia => {
            let (sn, cs) = (f.flow * 0.12).sin_cos();
            // (Close in, so it fills the screen; the kick pulls it closer.)
            let z = 0.92 - 0.2 * f.kick;
            let (mut a, mut b) = ((x * cs - y * sn) * z, (x * sn + y * cs) * z);
            let (ci, cr) = (f.drive * 0.17 + 0.9).sin_cos();
            let c = 0.785 - 0.03 * f.snap;
            let (cr, ci) = (cr * c, ci * c);
            let (mut n, mut m, mut trap) = (0.0, 0.0, 9.0f32);
            while n < 26.0 && m < 16.0 {
                (a, b) = (a * a - b * b + cr, 2.0 * a * b + ci);
                m = a * a + b * b;
                trap = trap.min((m - 0.25).abs());
                n += 1.0;
            }
            if m < 16.0 {
                return scale(pick(lut, trap * 3.0 + (a * 3.0).sin() * 0.15 + f.drive * 0.1), (0.3 + 0.7 * smooth(0.0, 0.2, trap)) * (0.55 + 0.6 * f.kick));
            }
            let s = n + 1.0 - (m.ln() * 0.5).log2();
            glow(scale(pick(lut, s * 0.06 - f.drive * 0.12), 0.3 + 0.7 * smooth(1.0, 8.0, s)), (0.05 / (trap + 0.05)) * 0.55 * f.hat)
        }
        // Sand on a drum skin: the note decides the figure.
        Scene::Cymatics => {
            let k = 11.0 + 5.0 * (f.flow * 0.13).sin() + 4.0 * f.snap;
            let mut sum = 0.0;
            for i in 0..7 {
                let (s, c) = (i as f32 * TAU / 7.0 + f.drive * 0.05).sin_cos();
                sum += (k * (x * c + y * s) + f.flow * 0.3).cos();
            }
            sum += 2.2 * (r * (18.0 + 8.0 * f.kick) - f.drive * 3.0).cos();
            let sand = 1.0 / (1.0 + 9.0 * sum * sum);
            let deep = smooth(0.0, 7.0, sum.abs());
            let edge = 1.0 - smooth(1.0, 1.75, r);
            let c = scale(pick(lut, sum * 0.05 + r * 0.35 - f.time * 0.03), (sand * (0.75 + 0.6 * f.kick) + deep * 0.75) * edge.max(0.12));
            glow(c, sand * sand * (0.12 + 0.6 * f.hat) * edge)
        }
        // Eyes, for ever, each inside the ring of the next. They look around
        // with the mids, their pupils jump with the bass, and they blink.
        Scene::Eyes => {
            let u = r.ln() * 1.55 - f.drive * 0.42;
            let a = y.atan2(x) / TAU * 9.0 + u.floor().rem_euclid(2.0) * 0.5 + f.flow * 0.08;
            let (cu, ca) = (u.floor(), a.rem_euclid(9.0).floor());
            let (ex, ey) = ((a.rem_euclid(1.0) - 0.5) * 2.0, (u.rem_euclid(1.0) - 0.5) * 2.0);
            let id = noise(cu.rem_euclid(64.0), ca);
            let blink = smooth(0.0, 0.12, ((f.time * 0.23 + id).fract() - 0.04).abs());
            let lid = (1.0 - ex * ex) * 0.72 * blink;
            let skin = scale(pick(lut, id * 0.3 + u * 0.12), 0.14 + 0.2 * (ex * 9.0 + ey * 7.0 + f.flow).sin().abs() * (0.5 + f.kick));
            if ey.abs() > lid {
                let rim = (-(ey.abs() - lid) * 14.0).exp();
                // Fine scales between them glitter with the treble.
                let scales = ((ex * 23.0).sin() * (ey * 19.0).sin()).max(0.0);
                return glow(skin, rim * (0.25 + 0.4 * f.hat) + scales * 0.6 * f.hat);
            }
            let look = (id * 40.0 + f.flow * 0.7).sin_cos();
            let d = (ex - look.0 * 0.22).hypot((ey - look.1 * 0.12) * 0.9);
            let pupil = 0.12 + 0.13 * f.kick;
            if d < pupil {
                let spot = (ex - look.0 * 0.22 + 0.06).hypot(ey - look.1 * 0.12 - 0.07);
                return if spot < 0.055 { [1.0; 3] } else { [0.0; 3] };
            }
            if d < 0.42 {
                let fibre = 0.6 + 0.4 * ((ey - look.1 * 0.12).atan2(ex - look.0 * 0.22) * 22.0).sin();
                return glow(scale(pick(lut, id + d * 0.9 + f.time * 0.05), fibre * (0.7 + 0.4 * f.snap)), 0.25 * f.hat);
            }
            scale([1.0, 0.95, 0.96], 0.98 - 0.45 * d)
        }
        // Clouds, lit from inside by the bass (the bolts are drawn after).
        Scene::Storm => {
            let (mut px, mut py) = (x * 1.3 + f.time * 0.12, y * 2.0);
            for i in 1..5 {
                let n = i as f32;
                px += 0.5 / n * (n * 1.9 * py + f.flow * 0.2 + n).sin();
                py += 0.4 / n * (n * 1.6 * px - f.time * 0.1).cos();
            }
            let cloud = 0.5 + 0.5 * (px * 1.7).sin() * (py * 1.5).cos();
            let lit = (-(x - 0.9 * (f.drive * 0.9).sin()).powi(2) * 1.4 - (y + 0.5).powi(2) * 1.2).exp();
            let c = pick(lut, cloud * 0.25 + 0.05 * f.drive);
            // Rain, that glitters with the treble.
            let col = ((x + y * 0.12) * 70.0).floor();
            let drop = (y * 1.3 - f.time * (2.2 + noise(col, 2.0)) + noise(col, 1.0) * 7.0).rem_euclid(1.0);
            let rain = if noise(col, 3.0) > 0.45 { smooth(0.86, 1.0, drop) } else { 0.0 };
            glow(scale(c, cloud * cloud * (0.85 + 2.6 * f.kick * lit + 0.5 * f.snap) * (1.0 - smooth(0.4, 1.3, y) * 0.6)), rain * (0.06 + 0.75 * f.hat))
        }
        _ => [0.0; 3],
    }
}

/// 5 × 7 signs of an alphabet nobody knows: a few strokes each.
fn sign(id: f32) -> u64 {
    let on = |k: f32| noise(id, k) > 0.42;
    let mut b = 0u64;
    let mut put = |x: usize, y: usize| b |= 1 << (y * 5 + x);
    if on(1.0) { (0..5).for_each(|x| put(x, 0)) }
    if on(2.0) { (0..5).for_each(|x| put(x, 3)) }
    if on(3.0) { (0..5).for_each(|x| put(x, 6)) }
    if on(4.0) { (0..7).for_each(|y| put(2, y)) }
    if on(5.0) { (0..4).for_each(|y| put(4, y)) }
    if on(6.0) { (3..7).for_each(|y| put(0, y)) }
    if on(7.0) { (0..5).for_each(|i| put(4 - i, i + 1)) }
    if b == 0 { 0x1F } else { b }
}

/// What a scene needs to draw one frame into `buf`.
pub struct Canvas<'a> {
    pub buf: &'a mut [Rgb],
    pub w: usize,
    pub h: usize,
}

impl Canvas<'_> {
    fn add(&mut self, x: i32, y: i32, c: Rgb, a: f32) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let px = &mut self.buf[y as usize * self.w + x as usize];
        for k in 0..3 {
            px[k] = (px[k] + c[k] * a).min(1.5);
        }
    }

    /// A dot of light, `size` pixels across its middle.
    fn dot(&mut self, x: f32, y: f32, size: f32, c: Rgb, a: f32) {
        let r = size.ceil() as i32;
        let (xi, yi) = (x.round() as i32, y.round() as i32);
        for dy in -r..=r {
            for dx in -r..=r {
                let d = (dx as f32).hypot(dy as f32) / (size + 0.5);
                if d < 1.0 {
                    self.add(xi + dx, yi + dy, c, a * (1.0 - d) * (1.0 - d) * 1.6);
                }
            }
        }
    }

    fn line(&mut self, (x0, y0): (f32, f32), (x1, y1): (f32, f32), size: f32, c: Rgb, a: f32) {
        let steps = ((x1 - x0).abs().max((y1 - y0).abs()) / size.max(1.0)).ceil().max(1.0) as usize;
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            self.dot(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, size, c, a);
        }
    }
}

impl Stage {
    fn rand(&mut self) -> f32 {
        self.n = (self.n + 1.0) % 9973.0;
        noise(self.n, 3.7)
    }

    /// Draws `scene` over what the feedback left, at strength `alpha`.
    /// `band(i, n)`: how loud the i-th of n bands is, low to high.
    pub fn draw(&mut self, scene: Scene, f: &Features, dt: f32, alpha: f32, band: &dyn Fn(usize, usize) -> f32, cv: &mut Canvas) {
        match scene {
            Scene::None => {}
            Scene::Fireworks => self.fireworks(f, dt, alpha, cv),
            Scene::Vortex => self.vortex(f, dt, alpha, band, cv),
            Scene::Rain(span) => self.rain(span, f, dt, alpha, band, cv),
            _ => {
                self.field(scene, f, alpha, cv);
                if scene == Scene::Storm {
                    self.lightning(f, dt, alpha, cv);
                }
            }
        }
    }

    /// The scenes that are worked out point by point: at half size (it's soft
    /// anyway), by a few threads.
    fn field(&mut self, scene: Scene, f: &Features, alpha: f32, cv: &mut Canvas) {
        let (w, h) = (cv.w.div_ceil(2) + 1, cv.h.div_ceil(2) + 1);
        self.small.resize(w * h, [0.0; 3]);
        let lut = palette(f.time);
        let half = cv.h as f32 / 2.0;
        let (cx, cy) = (cv.w as f32 / 2.0, half);
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4);
        let rows = h.div_ceil(threads);
        let fill = |part: usize, chunk: &mut [Rgb]| {
            for (i, px) in chunk.iter_mut().enumerate() {
                let (x, y) = ((i % w) as f32 * 2.0, (part * rows + i / w) as f32 * 2.0);
                *px = point(scene, f, &lut, (x - cx) / half, (y - cy) / half);
            }
        };
        if threads == 1 {
            // (In a browser there are no others.)
            fill(0, &mut self.small);
        } else {
            std::thread::scope(|s| {
                for (part, chunk) in self.small.chunks_mut(rows * w).enumerate() {
                    let fill = &fill;
                    s.spawn(move || fill(part, chunk));
                }
            });
        }
        // Back to full size, mixed with the trails.
        for y in 0..cv.h {
            let (j, fy) = (y / 2, (y % 2) as f32 * 0.5);
            for x in 0..cv.w {
                let (i, fx) = (x / 2, (x % 2) as f32 * 0.5);
                let at = j * w + i;
                let (a, b) = (self.small[at], self.small[at + 1]);
                let (c, d) = (self.small[(at + w).min(w * h - 1)], self.small[(at + w + 1).min(w * h - 1)]);
                let px = &mut cv.buf[y * cv.w + x];
                for k in 0..3 {
                    let top = a[k] + (b[k] - a[k]) * fx;
                    let new = top + (c[k] + (d[k] - c[k]) * fx - top) * fy;
                    px[k] += (new.min(1.5) - px[k]) * alpha;
                }
            }
        }
    }

    fn burst(&mut self, x: f32, y: f32, n: usize, speed: f32, hue: f32, crackle: bool) {
        let ring = self.rand() < 0.3;
        for i in 0..n {
            let a = (i as f32 + self.rand() * 0.6) / n as f32 * TAU;
            // A ball seen from the side: more of it in the middle; or a ring.
            let v = speed * if ring { 0.95 + 0.08 * self.rand() } else { (self.rand() + 0.02).sqrt() };
            let of = 0.9 + 0.9 * self.rand();
            let hue = hue + 0.05 * self.rand();
            self.sparks.push(Spark { x, y, vx: a.cos() * v, vy: a.sin() * v, life: of, of, hue, crackle });
        }
    }

    /// Shells go up on the bass, small ones pop on the snare, and the treble
    /// makes the falling sparks crackle.
    fn fireworks(&mut self, f: &Features, dt: f32, alpha: f32, cv: &mut Canvas) {
        let (w, h) = (cv.w as f32 / cv.h as f32, 1.0);
        if self.sparks.len() < 1400 {
            if f.beat {
                let (x, y, tone) = (w * (0.15 + 0.7 * self.rand()), h * (0.16 + 0.34 * self.rand()), self.rand());
                let big = (f.bass / 1.6).clamp(0.7, 1.5);
                self.burst(x, y, (150.0 * big) as usize, 0.52 * big, tone, true);
                self.burst(x, y, 50, 0.24 * big, tone + 0.45, false);
            }
            if f.snare {
                let (x, y, tone) = (w * (0.08 + 0.84 * self.rand()), h * (0.3 + 0.4 * self.rand()), self.rand());
                self.burst(x, y, 42, 0.26, tone, self.n as i32 % 2 == 0);
            }
            // (`hat` is 1 only on the hit itself.)
            if f.hat >= 1.0 {
                let (x, y) = (w * (0.05 + 0.9 * self.rand()), h * (0.1 + 0.6 * self.rand()));
                self.burst(x, y, 12, 0.13, 0.11, true);
            }
            // Embers while it's quiet.
            if self.sparks.len() < 40 {
                let (x, tone) = (w * self.rand(), self.rand());
                self.sparks.push(Spark { x, y: 1.02, vx: 0.05 * (tone - 0.5), vy: -0.75 - 0.3 * tone, life: 1.3, of: 1.3, hue: 0.08, crackle: false });
            }
        }
        let size = (cv.h as f32 / 240.0).max(0.6);
        let drag = (-dt * 1.7).exp();
        let mut i = 0;
        while i < self.sparks.len() {
            let s = &mut self.sparks[i];
            s.life -= dt;
            if s.life <= 0.0 {
                self.sparks.swap_remove(i);
                continue;
            }
            let from = (s.x * cv.h as f32, s.y * cv.h as f32);
            s.vx *= drag;
            s.vy = s.vy * drag + 0.32 * dt;
            s.x += s.vx * dt;
            s.y += s.vy * dt;
            let (s, left) = (*s, s.life / s.of);
            let to = (s.x * cv.h as f32, s.y * cv.h as f32);
            let hot = smooth(0.8, 1.0, left) * 0.6;
            let c = crate::hue(s.hue);
            let c = [c[0] + hot, c[1] + hot, c[2] + hot];
            cv.line(from, to, size, c, alpha * (0.25 + 0.75 * left));
            if s.crackle && left < 0.45 && f.hat > 0.25 && noise(i as f32, f.frame as f32 % 97.0) > 0.8 {
                cv.dot(to.0, to.1, size * 1.6, [1.0, 0.95, 0.8], alpha * f.hat);
            }
            i += 1;
        }
    }

    /// A galaxy: the bass throws it apart, it falls back together; each ring
    /// of stars shines with a band of its own.
    fn vortex(&mut self, f: &Features, dt: f32, alpha: f32, band: &dyn Fn(usize, usize) -> f32, cv: &mut Canvas) {
        const STARS: usize = 1500;
        while self.stars.len() < STARS {
            let i = self.stars.len() as f32;
            let home = 0.06 + 0.92 * noise(i, 1.0).sqrt();
            let arm = (i % 3.0) * TAU / 3.0 + home * 4.5 + (noise(i, 2.0) - 0.5) * 0.9;
            self.stars.push([home, arm, home, 0.0]);
        }
        let loud: [f32; 16] = std::array::from_fn(|b| band(b, 16).min(1.2));
        let (cx, cy, half) = (cv.w as f32 / 2.0, cv.h as f32 / 2.0, cv.h as f32 / 2.0);
        let size = (cv.h as f32 / 300.0).max(0.5);
        let (tilt, lean) = (0.62 + 0.2 * (f.time * 0.13).sin(), (f.time * 0.09).sin() * 0.5);
        let (sn, cs) = lean.sin_cos();
        let kick = if f.beat { 1.1 } else { 0.0 };
        for (i, s) in self.stars.iter_mut().enumerate() {
            let [r, a, home, v] = s;
            let own = noise(i as f32, 5.0);
            *v += kick * (0.35 + own) + (*home - *r) * 9.0 * dt;
            *v *= (-dt * 2.6).exp();
            *r = (*r + *v * dt).max(0.02);
            *a += dt * (0.35 + 0.5 * f.bass_att.min(2.0)) / (0.25 + *r);
            let l = loud[(*home * 15.9) as usize & 15];
            let (y, x) = a.sin_cos();
            let (x, y) = (x * *r * 1.45, y * *r * 1.45 * tilt);
            let (x, y) = (x * cs - y * sn, x * sn + y * cs);
            let twinkle = if own > 0.82 { f.hat } else { 0.0 };
            let mut c = crate::hue(0.58 + *home * 0.45 + f.time * 0.02);
            c = glow(scale(c, 0.8), 0.15 + twinkle);
            cv.dot(cx + x * half, cy + y * half, size * (1.1 + own + twinkle + 0.8 * l), c, alpha * (0.4 + 1.6 * l + 0.8 * twinkle));
        }
        cv.dot(cx, cy, half * (0.1 + 0.12 * f.kick), [1.0, 0.78, 0.5], alpha * (0.2 + 0.4 * f.kick));
    }

    /// Every snare, and every hard kick, is a stroke of lightning.
    fn lightning(&mut self, f: &Features, dt: f32, alpha: f32, cv: &mut Canvas) {
        let (w, h) = (cv.w as f32, cv.h as f32);
        if (f.snare || f.beat) && self.bolts.len() < 7 {
            let (mut x, mut y) = (w * (0.1 + 0.8 * self.rand()), 0.0);
            let lean = (self.rand() - 0.5) * 0.6;
            let mut main = vec![(x, y)];
            while y < h * 0.95 {
                y += h * (0.02 + 0.035 * self.rand());
                x += h * (0.11 * (self.rand() - 0.5) + 0.025 * lean);
                main.push((x, y));
                if self.rand() < 0.16 && self.bolts.len() < 12 {
                    let (mut bx, mut by) = (x, y);
                    let side = if self.rand() < 0.5 { -1.0 } else { 1.0 };
                    let mut twig = vec![(bx, by)];
                    for _ in 0..(4.0 + 7.0 * self.rand()) as usize {
                        bx += h * side * (0.008 + 0.05 * self.rand());
                        by += h * 0.035 * self.rand();
                        twig.push((bx, by));
                    }
                    self.bolts.push((twig, 0.45));
                }
            }
            self.bolts.push((main, 1.0));
        }
        let size = (h / 260.0).max(0.6);
        for (path, life) in &mut self.bolts {
            // It flickers, as they do.
            let on = *life * (0.55 + 0.45 * noise(f.frame as f32 % 89.0, path.len() as f32));
            for p in path.windows(2) {
                cv.line(p[0], p[1], size * 2.6 * *life, [0.35, 0.4, 1.0], alpha * on * 0.7);
                cv.line(p[0], p[1], size, [0.9, 0.92, 1.0], alpha * on);
            }
            *life -= dt * 3.2;
        }
        self.bolts.retain(|b| b.1 > 0.0);
    }

    /// Columns of writing, falling as fast as their band is loud. A kick
    /// lights up everything that is written; the treble changes the signs.
    fn rain(&mut self, span: f32, f: &Features, dt: f32, alpha: f32, band: &dyn Fn(usize, usize) -> f32, cv: &mut Canvas) {
        let dot = (cv.h as f32 / 216.0).round().max(1.0) as usize;
        let (cw, ch) = (6 * dot, 9 * dot);
        let (cols, rows) = (cv.w.div_ceil(cw), cv.h.div_ceil(ch));
        if self.drops.len() != cols * 2 {
            self.drops = (0..cols * 2).map(|c| noise(c as f32, 8.0) * rows as f32 * 2.0 - if c >= cols { rows as f32 } else { 0.0 }).collect();
        }
        let half = cols.div_ceil(2).max(1);
        for i in 0..cols * 2 {
            let c = i % cols;
            // The bass falls in the middle, the treble at the sides.
            let from_middle = (c as i32 - cols as i32 / 2).unsigned_abs() as usize;
            let loud = band(from_middle.min(half - 1), half).min(1.3);
            let tail = 7.0 + noise(c as f32, 4.0) * 12.0 + 8.0 * loud;
            let d = &mut self.drops[i];
            *d += dt * (4.0 + 9.0 * noise(i as f32, 6.0) + 26.0 * loud);
            if *d - tail > rows as f32 {
                *d = -noise(i as f32, f.frame as f32 % 211.0) * 14.0;
            }
            let head = d.floor() as i32;
            let base = if span > 0.0 { crate::hue(0.5 + span * from_middle as f32 / half as f32 + f.time * 0.04) } else { [0.08, 1.0, 0.28] };
            for r in (head - tail as i32).max(0)..=head.min(rows as i32 - 1) {
                let back = (head - r) as f32;
                let fade = 1.0 - back / tail;
                // Most signs stay; now and then one changes, more often with the treble.
                let every = if noise(c as f32, r as f32) > 0.75 { 0.12 + 0.3 * f.treb_att } else { 0.02 };
                let glyph = sign(c as f32 * 7.0 + r as f32 * 3.0 + (f.time * every * 20.0 + noise(r as f32, c as f32)).floor());
                let (col, a) = if back < 1.0 { (glow(scale(base, 0.6), 0.75), 1.0) } else { (base, fade * fade * (0.3 + 0.5 * loud) + fade * 0.55 * f.kick) };
                let (x0, y0) = (c * cw + dot / 2, r as usize * ch + dot);
                for bit in 0..35 {
                    if glyph >> bit & 1 == 1 {
                        let (gx, gy) = (x0 + bit % 5 * dot, y0 + bit / 5 * dot);
                        for yy in 0..dot {
                            for xx in 0..dot {
                                cv.add((gx + xx) as i32, (gy + yy) as i32, col, a * alpha * 0.8);
                            }
                        }
                    }
                }
            }
        }
    }
}
