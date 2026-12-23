//! G-Drop's presets: original, each a small function of the music.

use crate::{hue, Features, Params, Point, Preset};

const AMBER: [f32; 3] = [1.0, 0.7, 0.12];
const GREEN: [f32; 3] = [0.17, 0.93, 0.24];

pub static PRESETS: &[Preset] = &[
    Preset {
        name: "Amber Tunnel",
        frame: |f, p| {
            p.zoom = 1.035 + 0.02 * (f.bass_att - 1.0);
            p.rot = 0.012 * (f.time * 0.4).sin();
            p.decay = 0.965;
            p.tint = [1.0, 0.97, 0.9];
            p.wave_mode = 0;
            p.wave = AMBER;
            p.wave_alpha = 0.9;
            p.wave_thick = true;
        },
        point: None,
    },
    Preset {
        name: "Green Scope Drift",
        frame: |f, p| {
            p.zoom = 1.008;
            p.dy = -0.004;
            p.warp = 0.6;
            p.decay = 0.95;
            p.wave_mode = 1;
            p.wave = GREEN;
            p.wave_y = 0.5 + 0.1 * (f.time * 0.7).sin();
            p.wave_scale = 1.0 + 0.4 * f.mid;
        },
        point: None,
    },
    Preset {
        name: "Kaleido Bloom",
        frame: |f, p| {
            p.zoom = 0.985;
            p.decay = 0.97;
            p.wave_mode = 3;
            p.wave = hue(f.time * 0.05);
            p.wave_alpha = 0.7;
            p.shapes[0].on = true;
            p.shapes[0].sides = 6;
            p.shapes[0].rad = 0.05 + 0.08 * f.bass;
            p.shapes[0].ang = f.time;
            p.shapes[0].color = hue(f.time * 0.05 + 0.5);
            p.shapes[0].alpha = 0.35;
        },
        point: Some(|f, _p, _x, _y, rad, ang, pt| {
            pt.rot = 0.04 * (ang * 6.0 + f.time).sin() * rad;
        }),
    },
    Preset {
        name: "Spiral Galaxy",
        frame: |f, p| {
            p.zoom = 1.02;
            p.zoom_exp = 1.3;
            p.rot = 0.03 + 0.02 * f.treb_att;
            p.decay = 0.975;
            p.wave_mode = 3;
            p.wave = hue(f.time * 0.03);
            p.wave_scale = 1.4;
        },
        point: None,
    },
    Preset {
        name: "Bass Pulse",
        frame: |f, p| {
            p.zoom = 1.0 + 0.07 * (f.bass - 0.8).max(0.0);
            p.decay = 0.93;
            p.wave_mode = 0;
            p.wave = [1.0, 0.3, 0.2];
            p.shapes[0].on = true;
            p.shapes[0].rad = 0.06 + 0.12 * f.bass;
            p.shapes[0].color = [1.0, 0.25, 0.15];
            p.shapes[0].alpha = if f.beat { 0.9 } else { 0.25 };
        },
        point: None,
    },
    Preset {
        name: "Ocean Waves",
        frame: |f, p| {
            p.warp = 2.5;
            p.warp_speed = 0.6;
            p.zoom = 1.005;
            p.decay = 0.96;
            p.tint = [0.9, 0.97, 1.0];
            p.wave_mode = 1;
            p.wave = [0.3, 0.6, 1.0];
            p.wave_y = 0.35 + 0.05 * f.bass_att;
            p.wave_thick = true;
        },
        point: None,
    },
    Preset {
        name: "Fire Rise",
        frame: |f, p| {
            p.dy = 0.011;
            p.warp = 1.4;
            p.decay = 0.955;
            p.tint = [1.0, 0.88, 0.65];
            p.wave_mode = 2;
            p.wave = [1.0, 0.45, 0.1];
            p.wave_y = 0.12;
            p.wave_scale = 1.0 + 0.3 * f.bass_att;
        },
        point: None,
    },
    Preset {
        name: "Hypno Rings",
        frame: |f, p| {
            p.zoom = 0.97;
            p.decay = 0.985;
            p.wave_mode = 0;
            p.wave = hue(f.time * 0.08);
            p.wave_scale = 0.6;
            p.wave_alpha = 0.8;
        },
        point: None,
    },
    Preset {
        name: "Butterfly",
        frame: |f, p| {
            p.zoom = 1.02;
            p.rot = 0.02 * (f.time * 0.5).sin();
            p.decay = 0.955;
            p.wave_mode = 5;
            p.wave = [0.95, 0.35, 0.9];
            p.wave_scale = 1.0 + 0.3 * f.treb;
        },
        point: None,
    },
    Preset {
        name: "Neon Grid",
        frame: |f, p| {
            p.sx = 1.0 + 0.012 * (f.time * 0.9).sin();
            p.sy = 1.0 + 0.012 * (f.time * 0.7).cos();
            p.decay = 0.97;
            p.wave_mode = 3;
            p.wave = [0.2, 1.0, 0.95];
            p.border = 0.01;
            p.border_color = [0.0, 0.2, 0.25];
        },
        point: None,
    },
    Preset {
        name: "Vortex",
        frame: |f, p| {
            p.zoom = 1.03;
            p.decay = 0.97;
            p.wave_mode = 0;
            p.wave = hue(f.time * 0.04 + 0.6);
            p.wave_thick = true;
        },
        point: Some(|f, _p, _x, _y, rad, _ang, pt| {
            pt.rot = (0.12 + 0.05 * f.mid_att) * (1.0 - rad).max(0.0);
        }),
    },
    Preset {
        name: "Starfield",
        frame: |_f, p| {
            p.zoom = 1.05;
            p.zoom_exp = 1.6;
            p.warp = 0.2;
            p.decay = 0.93;
            p.wave_mode = 3;
            p.wave = [1.0, 1.0, 1.0];
            p.wave_scale = 2.2;
        },
        point: None,
    },
    Preset {
        name: "Liquid Mercury",
        frame: |f, p| {
            p.warp = 3.2;
            p.warp_speed = 0.5;
            p.decay = 0.975;
            p.gamma = 1.4;
            p.wave_mode = 0;
            p.wave = [0.8, 0.85, 0.9];
            p.wave_scale = 0.9 + 0.3 * f.vol;
        },
        point: None,
    },
    Preset {
        name: "Heartbeat",
        frame: |f, p| {
            p.zoom = 0.99;
            p.decay = 0.94;
            p.wave_mode = 1;
            p.wave = [1.0, 0.2, 0.3];
            p.shapes[0].on = f.beat || f.bass > 1.2;
            p.shapes[0].sides = 6;
            p.shapes[0].rad = 0.18;
            p.shapes[0].color = [1.0, 0.1, 0.2];
            p.shapes[0].alpha = 0.6;
        },
        point: None,
    },
    Preset {
        name: "Aurora",
        frame: |f, p| {
            p.dy = -0.003;
            p.warp = 2.0;
            p.decay = 0.975;
            p.tint = [0.96, 1.0, 0.98];
            p.wave_mode = 1;
            p.wave = hue(0.35 + 0.15 * (f.time * 0.2).sin());
            p.wave_y = 0.72;
            p.wave_thick = true;
        },
        point: None,
    },
    Preset {
        name: "Pinwheel",
        frame: |f, p| {
            p.zoom = 1.01;
            p.decay = 0.965;
            p.wave_mode = 3;
            p.wave = AMBER;
            p.shapes[0].on = true;
            p.shapes[0].sides = 3;
            p.shapes[0].ang = f.time * 1.5;
            p.shapes[0].rad = 0.12 + 0.06 * f.treb;
            p.shapes[0].color = hue(f.time * 0.06);
            p.shapes[0].alpha = 0.4;
        },
        point: Some(|f, _p, _x, _y, rad, ang, pt| {
            pt.rot = 0.03 * (ang * 4.0 - f.time).sin() * rad;
        }),
    },
    Preset {
        name: "Deep Space",
        frame: |f, p| {
            p.zoom = 1.015;
            p.rot = 0.005;
            p.decay = 0.99;
            p.wave_mode = 3;
            p.wave = hue(0.6 + 0.1 * f.treb_att);
            p.wave_alpha = 0.5;
        },
        point: None,
    },
    Preset {
        name: "Plasma Pool",
        frame: |f, p| {
            p.warp = 4.0;
            p.warp_scale = 0.5;
            p.decay = 0.96;
            p.wave_mode = 0;
            p.wave_alpha = 0.3;
            p.wave = hue(f.time * 0.1 + 0.3);
            p.shapes[0].on = true;
            p.shapes[0].x = 0.5 + 0.25 * (f.time * 0.4).sin();
            p.shapes[0].y = 0.5 + 0.25 * (f.time * 0.31).cos();
            p.shapes[0].rad = 0.1 + 0.05 * f.bass;
            p.shapes[0].color = hue(f.time * 0.1);
            p.shapes[0].alpha = 0.5;
        },
        point: None,
    },
    Preset {
        name: "Equalizer Rain",
        frame: |_f, p| {
            // Content falls: each frame pulls from just above.
            p.dy = 0.012;
            p.decay = 0.95;
            p.wave_mode = 2;
            p.wave = GREEN;
            p.wave_y = 0.92;
            p.wave_scale = 0.8;
            p.wrap = false;
        },
        point: None,
    },
    Preset {
        name: "Mirror Hall",
        frame: |f, p| {
            p.zoom = 1.012;
            p.decay = 0.965;
            p.wave_mode = 4;
            p.wave = hue(f.time * 0.07 + 0.2);
            p.wave_x = 0.5;
        },
        point: Some(|_f, _p, x, _y, _rad, _ang, pt| {
            pt.dx = (x - 0.5).signum() * 0.006;
        }),
    },
    Preset {
        name: "Solar Flare",
        frame: |f, p| {
            p.zoom = 1.03 + 0.03 * f.treb_att;
            p.decay = 0.96;
            p.wave_mode = 0;
            p.wave = AMBER;
            p.wave_thick = true;
            p.wave_scale = 1.3;
            p.border = 0.006;
            p.border_color = [0.25, 0.12, 0.0];
        },
        point: None,
    },
    Preset {
        name: "Wobble Scope",
        frame: |f, p| {
            p.warp = 1.6;
            p.rot = 0.008 * (f.time * 0.3).cos();
            p.decay = 0.955;
            p.wave_mode = 4;
            p.wave = [0.6, 0.9, 1.0];
            p.wave_x = 0.5 + 0.2 * (f.time * 0.6).sin();
        },
        point: None,
    },
    Preset {
        name: "Night Drive",
        frame: |f, p| {
            p.zoom = 1.025;
            p.cx = 0.5 + 0.1 * (f.time * 0.25).sin();
            p.cy = 0.5 + 0.06 * (f.time * 0.21).cos();
            p.decay = 0.97;
            p.tint = [0.98, 0.94, 1.0];
            p.wave_mode = 1;
            p.wave = [0.75, 0.4, 1.0];
        },
        point: None,
    },
    Preset {
        name: "Crystal Shards",
        frame: |f, p| {
            p.zoom = 0.985;
            p.decay = 0.975;
            p.wave_mode = 5;
            p.wave = [0.7, 0.95, 1.0];
            for (k, s) in p.shapes.iter_mut().enumerate() {
                s.on = true;
                s.sides = 5;
                s.ang = f.time * if k == 0 { 0.8 } else { -1.1 };
                s.rad = 0.08 + 0.05 * f.mid;
                s.x = 0.5 + 0.2 * (f.time * 0.5 + k as f32 * 3.1).sin();
                s.y = 0.5 + 0.2 * (f.time * 0.4 + k as f32 * 1.7).cos();
                s.color = hue(f.time * 0.05 + k as f32 * 0.5);
                s.alpha = 0.3;
            }
        },
        point: None,
    },
    Preset {
        name: "Llama Glow",
        frame: |f, p| {
            p.zoom = 1.02;
            p.rot = 0.01 * (f.time * 0.2).sin();
            p.decay = 0.97;
            p.tint = [1.0, 0.98, 0.92];
            p.wave_mode = if (f.time / 8.0) as u32 % 2 == 0 { 1 } else { 0 };
            p.wave = if p.wave_mode == 1 { GREEN } else { AMBER };
            p.wave_thick = true;
        },
        point: None,
    },
    Preset {
        name: "Kaleidoscope",
        frame: |f, p| {
            p.zoom = 1.015 + 0.01 * f.bass_att;
            p.rot = 0.02;
            p.decay = 0.97;
            p.mirror = 2;
            p.wave_mode = 3;
            p.wave = hue(f.time * 0.06);
            p.wave_x = 0.35;
            p.wave_y = 0.62;
            p.wave_scale = 1.3;
        },
        point: None,
    },
    Preset {
        name: "Classic Analyzer",
        frame: |f, p| {
            // Bars leave trails that rise and fade, like peak hold.
            p.dy = -0.006;
            p.warp = 0.0;
            p.decay = 0.9;
            p.wrap = false;
            p.wave_mode = 6;
            p.wave = if f.beat { [0.85, 1.0, 0.3] } else { GREEN };
            p.wave_y = 0.08;
            p.wave_scale = 1.1;
        },
        point: None,
    },
    Preset {
        name: "Sunburst",
        frame: |f, p| {
            p.zoom = 1.025;
            p.rot = 0.01 + 0.01 * f.treb_att;
            p.decay = 0.955;
            p.tint = [1.0, 0.95, 0.85];
            p.wave_mode = 7;
            p.wave = AMBER;
            p.wave_scale = 1.2 + 0.4 * f.bass_att;
        },
        point: None,
    },
    Preset {
        name: "Rorschach",
        frame: |f, p| {
            p.warp = 2.4;
            p.warp_speed = 0.7;
            p.zoom = 1.004;
            p.decay = 0.98;
            p.mirror = 1;
            p.wave_mode = 4;
            p.wave = [0.75, 0.45, 1.0];
            p.wave_x = 0.3 + 0.1 * (f.time * 0.5).sin();
            p.wave_alpha = 0.6;
        },
        point: None,
    },
    Preset {
        name: "Lava Lamp",
        frame: |f, p| {
            p.warp = 3.0;
            p.warp_speed = 0.4;
            p.dy = -0.002;
            p.decay = 0.985;
            p.tint = [1.0, 0.92, 0.8];
            p.wave_alpha = 0.0;
            for (k, s) in p.shapes.iter_mut().enumerate() {
                let k = k as f32;
                s.on = true;
                s.sides = 40;
                s.x = 0.5 + 0.2 * (f.time * (0.13 + 0.05 * k) + k * 2.0).sin();
                s.y = 0.5 + 0.3 * (f.time * (0.09 + 0.04 * k) + k).sin();
                s.rad = 0.07 + 0.04 * f.bass_att + 0.02 * k;
                s.color = if k == 0.0 { [1.0, 0.35, 0.1] } else { [1.0, 0.15, 0.4] };
                s.alpha = 0.35;
            }
        },
        point: None,
    },
    Preset {
        name: "Hyperspace",
        frame: |f, p| {
            p.zoom = 1.07 + 0.04 * f.bass_att;
            p.zoom_exp = 2.0;
            p.decay = 0.9;
            p.tint = [0.95, 0.97, 1.0];
            p.wave_mode = 7;
            p.wave = [0.75, 0.85, 1.0];
            p.wave_scale = 0.8;
            p.wave_alpha = 0.7;
        },
        point: None,
    },
    Preset {
        name: "Snowflake",
        frame: |f, p| {
            p.zoom = 0.99;
            p.rot = 0.025;
            p.decay = 0.975;
            p.mirror = 2;
            p.tint = [0.96, 0.99, 1.0];
            p.wave_mode = 0;
            p.wave = [0.8, 0.95, 1.0];
            p.wave_x = 0.3;
            p.wave_y = 0.7;
            p.wave_scale = 0.5 + 0.3 * f.treb;
        },
        point: None,
    },
    Preset {
        name: "Disco Floor",
        frame: |f, p| {
            p.zoom = 1.01;
            p.decay = 0.93;
            p.mirror = 2;
            p.wave_mode = 6;
            p.wave = hue(f.time * 0.12);
            p.wave_y = 0.5;
            p.wave_scale = 0.9;
            p.border = if f.beat { 0.02 } else { 0.0 };
            p.border_color = hue(f.time * 0.12 + 0.5);
        },
        point: None,
    },
    Preset {
        name: "Tidal Sun",
        frame: |f, p| {
            p.warp = 2.0;
            p.dy = -0.004;
            p.decay = 0.965;
            p.wave_mode = 7;
            p.wave = hue(0.08 + 0.06 * (f.time * 0.3).sin());
            p.wave_y = 0.4;
            p.wave_scale = 1.0 + 0.5 * f.bass_att;
        },
        point: None,
    },
    Preset {
        name: "Electric Sheep",
        frame: |f, p| {
            p.warp = 1.8;
            p.zoom = 1.012;
            p.decay = 0.97;
            p.mirror = 1;
            p.gamma = 1.3;
            p.wave_mode = 5;
            p.wave = hue(f.time * 0.05 + 0.7);
            p.wave_scale = 1.0 + 0.4 * f.mid;
        },
        point: Some(|f, _p, _x, y, _rad, _ang, pt| {
            pt.dx = 0.004 * (y * 9.0 + f.time).sin();
        }),
    },
    Preset {
        name: "Retro TV",
        frame: |f, p| {
            p.sx = 1.0 + 0.01 * (f.time * 1.3).sin();
            p.sy = 1.0 + 0.01 * (f.time * 1.1).cos();
            p.warp = 0.0;
            p.dy = -0.004;
            p.decay = 0.9;
            p.tint = [1.0, 0.96, 0.85];
            p.wave_mode = 6;
            p.wave = AMBER;
            p.wave_y = 0.15;
            p.border = 0.03;
            p.border_color = [0.08, 0.06, 0.02];
        },
        point: None,
    },
    Preset {
        name: "Ink Drop",
        frame: |f, p| {
            // Drawn light on dark, shown inverted: ink spreading on paper.
            p.warp = 1.5;
            p.zoom = 1.01;
            p.decay = 0.97;
            p.invert = true;
            p.wave_mode = 0;
            p.wave = [0.9, 0.8, 0.5];
            p.wave_thick = true;
            p.wave_scale = 0.8 + 0.4 * f.bass_att;
        },
        point: None,
    },
    Preset {
        name: "Mandala",
        frame: |f, p| {
            p.zoom = 0.995;
            p.decay = 0.94;
            p.mirror = 2;
            p.wave_mode = 7;
            p.wave = hue(f.time * 0.03 + 0.1);
            p.wave_alpha = 0.3;
            p.wave_x = 0.3;
            p.wave_y = 0.7;
            for (k, s) in p.shapes.iter_mut().enumerate() {
                s.on = true;
                s.sides = if k == 0 { 8 } else { 5 };
                s.ang = f.time * if k == 0 { 0.6 } else { -0.9 };
                s.x = 0.3;
                s.y = 0.7;
                s.rad = 0.06 + 0.05 * if k == 0 { f.bass } else { f.treb };
                s.color = hue(f.time * 0.03 + 0.4 + k as f32 * 0.3);
                s.alpha = 0.15;
            }
        },
        point: None,
    },
    Preset {
        name: "Bass Cannon",
        frame: |f, p| {
            p.zoom = 1.0 + if f.beat { 0.15 } else { 0.02 * f.bass_att };
            p.warp = 0.0;
            p.decay = 0.86;
            p.wave_mode = 6;
            p.wave = [1.0, 0.25, 0.15];
            p.wave_y = 0.3;
            p.shapes[0].on = f.beat;
            p.shapes[0].sides = 48;
            p.shapes[0].rad = 0.25;
            p.shapes[0].color = [1.0, 0.6, 0.3];
            p.shapes[0].alpha = 0.25;
        },
        point: None,
    },
    Preset {
        name: "Tron Horizon",
        frame: |f, p| {
            // Everything streams toward a vanishing point high in the frame.
            p.zoom = 0.97;
            p.cy = 0.8;
            p.warp = 0.0;
            p.decay = 0.95;
            p.wrap = false;
            p.wave_mode = 6;
            p.wave = if f.beat { [1.0, 0.3, 0.9] } else { [0.2, 0.9, 1.0] };
            p.wave_y = 0.1;
            p.wave_scale = 0.9 + 0.2 * f.vol;
        },
        point: None,
    },
    // The clean looks: bars and rings on black, little or no smear.
    Preset {
        name: "Pulse Ring",
        frame: |f, p| {
            p.zoom = 1.0 + 0.04 * (f.bass - 0.9).max(0.0);
            p.warp = 0.0;
            p.decay = 0.8;
            p.wrap = false;
            p.wave_mode = 8;
            p.wave_span = 1.0;
            p.wave_hue = f.time * 0.03;
            p.shapes[0].on = true;
            p.shapes[0].sides = 48;
            p.shapes[0].rad = 0.1 + 0.04 * f.bass;
            p.shapes[0].color = hue(f.time * 0.03);
            p.shapes[0].alpha = if f.beat { 0.3 } else { 0.08 };
        },
        point: None,
    },
    Preset {
        name: "Neon Halo",
        frame: |f, p| {
            // The bars streak outward into a halo.
            p.zoom = 1.045;
            p.warp = 0.0;
            p.decay = 0.92;
            p.wrap = false;
            p.wave_mode = 8;
            p.wave = if f.beat { [1.0, 0.25, 0.85] } else { [0.15, 0.85, 1.0] };
            p.wave_scale = 0.9 + 0.3 * f.vol;
        },
        point: None,
    },
    Preset {
        name: "Glass Ring",
        frame: |f, p| {
            // Trails fall into the middle and turn slowly.
            p.zoom = 0.965;
            p.rot = 0.012;
            p.warp = 0.0;
            p.decay = 0.9;
            p.wrap = false;
            p.tint = [0.92, 0.96, 1.0];
            p.wave_mode = 8;
            p.wave_span = 0.25;
            p.wave_hue = 0.52 + 0.05 * (f.time * 0.2).sin();
        },
        point: None,
    },
    Preset {
        name: "Sunset Ring",
        frame: |f, p| {
            p.zoom = 1.015;
            p.warp = 0.0;
            p.decay = 0.88;
            p.wrap = false;
            p.wave_mode = 8;
            p.wave_span = 0.16;
            p.wave_hue = 0.96;
            p.wave_y = 0.5 + 0.02 * (f.bass_att - 1.0);
        },
        point: None,
    },
    Preset {
        name: "Mirror Bars",
        frame: |f, p| {
            p.zoom = 1.0;
            p.warp = 0.0;
            p.decay = 0.78;
            p.wrap = false;
            p.wave_mode = 9;
            p.wave_span = 0.8;
            p.wave_hue = f.time * 0.02;
        },
        point: None,
    },
    Preset {
        name: "Midnight Bars",
        frame: |f, p| {
            // A soft glow spreads from the bars.
            p.zoom = 1.02;
            p.warp = 0.0;
            p.decay = 0.9;
            p.wrap = false;
            p.wave_mode = 9;
            p.wave_span = 0.18;
            p.wave_hue = 0.58;
            p.wave_alpha = if f.beat { 1.0 } else { 0.7 };
        },
        point: None,
    },
    Preset {
        name: "Skyline",
        frame: |_f, p| {
            p.zoom = 1.0;
            p.warp = 0.0;
            p.decay = 0.75;
            p.wrap = false;
            p.wave_mode = 6;
            p.wave_span = 0.3;
            p.wave_hue = 0.45;
            p.wave_y = 0.04;
            p.wave_scale = 1.15;
        },
        point: None,
    },
    Preset {
        name: "Afterglow",
        frame: |f, p| {
            // Bars that melt: the trails drift and stay a long while.
            p.zoom = 1.01;
            p.warp = 0.5;
            p.decay = 0.965;
            p.tint = [1.0, 0.95, 0.9];
            p.wave_mode = 9;
            p.wave_span = 0.2;
            p.wave_hue = 0.9 + 0.1 * (f.time * 0.1).sin();
            p.wave_alpha = 0.5;
        },
        point: None,
    },
    Preset {
        name: "Nautilus",
        frame: |f, p| {
            p.zoom = 1.012;
            p.rot = 0.01;
            p.decay = 0.95;
            p.wave_mode = 10;
            p.wave_n = 4.0;
            p.wave = hue(0.08 + 0.04 * (f.time * 0.2).sin());
            p.wave_thick = true;
        },
        point: None,
    },
    Preset {
        name: "Black Hole",
        frame: |f, p| {
            p.zoom = 0.965;
            p.rot = 0.05 + 0.02 * f.bass_att;
            p.decay = 0.965;
            p.tint = [0.96, 0.93, 1.0];
            p.wave_mode = 10;
            p.wave_n = 2.0;
            p.wave = [0.75, 0.45, 1.0];
            p.wave_scale = 1.5;
        },
        point: None,
    },
    Preset {
        name: "Candy Swirl",
        frame: |f, p| {
            p.zoom = 1.02;
            p.rot = -0.025;
            p.decay = 0.96;
            p.wave_mode = 10;
            p.wave_n = 7.0;
            p.wave = hue(f.time * 0.12);
            p.mirror = 1;
        },
        point: None,
    },
    Preset {
        name: "Whirlpool",
        frame: |_, p| {
            p.zoom = 0.99;
            p.decay = 0.96;
            p.tint = [0.9, 0.98, 1.0];
            p.wave_mode = 10;
            p.wave_n = 3.0;
            p.wave = [0.2, 0.75, 1.0];
            p.wave_thick = true;
        },
        point: Some(|f, _p, _x, _y, rad, _ang, pt| {
            pt.rot = 0.07 * (1.0 - rad).max(0.0) * (0.6 + 0.4 * f.bass_att);
        }),
    },
    Preset {
        name: "Double Helix",
        frame: |f, p| {
            p.dx = 0.004;
            p.decay = 0.9;
            p.wave_mode = 11;
            p.wave_n = 2.0;
            p.wave_span = 0.5;
            p.wave_hue = f.time * 0.04;
            p.wave_alpha = 0.6;
        },
        point: None,
    },
    Preset {
        name: "DNA Lab",
        frame: |_, p| {
            p.zoom = 1.01;
            p.decay = 0.93;
            p.tint = [0.85, 1.0, 0.95];
            p.wave_mode = 11;
            p.wave_n = 3.0;
            p.wave = [0.2, 1.0, 0.7];
            p.wave_alpha = 0.55;
        },
        point: None,
    },
    Preset {
        name: "Rope Bridge",
        frame: |_, p| {
            p.dy = 0.006;
            p.warp = 1.2;
            p.decay = 0.955;
            p.wave_mode = 11;
            p.wave_n = 1.0;
            p.wave_span = 0.15;
            p.wave_hue = 0.05;
            p.wave_alpha = 0.4;
            p.wave_y = 0.35;
        },
        point: None,
    },
    Preset {
        name: "Woven Light",
        frame: |f, p| {
            p.zoom = 1.015;
            p.decay = 0.95;
            p.wave_mode = 11;
            p.wave_n = 4.0;
            p.wave_span = 1.0;
            p.wave_hue = f.time * 0.06;
            p.wave_alpha = 0.35;
            p.mirror = 2;
            p.wave_y = 0.7;
        },
        point: None,
    },
    Preset {
        name: "Rose Window",
        frame: |_, p| {
            p.zoom = 1.01;
            p.rot = 0.008;
            p.decay = 0.955;
            p.wave_mode = 12;
            p.wave_n = 5.0;
            p.wave = [1.0, 0.2, 0.4];
            p.wave_alpha = 0.6;
        },
        point: None,
    },
    Preset {
        name: "Daisy Chain",
        frame: |f, p| {
            p.zoom = 0.98;
            p.decay = 0.965;
            p.wave_mode = 12;
            p.wave_n = 8.0;
            p.wave = hue(f.time * 0.07);
            p.wave_scale = 1.2;
        },
        point: None,
    },
    Preset {
        name: "Clover",
        frame: |f, p| {
            p.zoom = 1.025;
            p.rot = 0.02 * (f.time * 0.5).sin();
            p.decay = 0.95;
            p.tint = [0.9, 1.0, 0.85];
            p.wave_mode = 12;
            p.wave_n = 2.0;
            p.wave = GREEN;
            p.wave_thick = true;
        },
        point: None,
    },
    Preset {
        name: "Lotus",
        frame: |f, p| {
            p.zoom = 1.012;
            p.warp = 0.4;
            p.decay = 0.965;
            p.tint = [1.0, 0.94, 0.99];
            p.wave_mode = 12;
            p.wave_n = 6.0;
            p.wave = [1.0, 0.55, 0.85];
            p.wave_alpha = 0.5;
            p.shapes[0].on = true;
            p.shapes[0].rad = 0.05 + 0.06 * f.bass_att;
            p.shapes[0].color = AMBER;
            p.shapes[0].alpha = 0.3;
        },
        point: None,
    },
    Preset {
        name: "Stained Glass",
        frame: |f, p| {
            p.zoom = 1.03;
            p.rot = 0.01;
            p.decay = 0.965;
            p.wave_mode = 13;
            p.wave_n = 6.0;
            p.wave_span = 1.0;
            p.wave_hue = f.time * 0.05;
            p.wave_thick = true;
        },
        point: None,
    },
    Preset {
        name: "Triangle Trip",
        frame: |f, p| {
            p.zoom = 0.97;
            p.rot = 0.015;
            p.decay = 0.97;
            p.wave_mode = 13;
            p.wave_n = 3.0;
            p.wave = hue(f.time * 0.09);
            p.wave_alpha = 0.7;
        },
        point: None,
    },
    Preset {
        name: "Square Dance",
        frame: |f, p| {
            p.zoom = 1.0 + 0.05 * (f.bass - 0.7).max(0.0);
            p.rot = 0.03 * (f.time * 0.6).sin();
            p.decay = 0.95;
            p.wave_mode = 13;
            p.wave_n = 4.0;
            p.wave_span = 0.25;
            p.wave_hue = 0.55;
            p.wave_thick = true;
        },
        point: None,
    },
    Preset {
        name: "Pentagram Dreams",
        frame: |_, p| {
            p.zoom = 1.018;
            p.decay = 0.965;
            p.tint = [1.0, 0.92, 0.88];
            p.wave_mode = 13;
            p.wave_n = 5.0;
            p.wave = [1.0, 0.35, 0.2];
            p.wave_scale = 1.4;
        },
        point: Some(|f, _p, _x, _y, rad, ang, pt| {
            pt.zoom += 0.02 * (ang * 5.0 + f.time).cos() * rad;
        }),
    },
    Preset {
        name: "Fireworks",
        frame: |f, p| {
            p.zoom = 1.004;
            p.dy = -0.002;
            p.decay = 0.93;
            p.wave_mode = 14;
            p.wave_span = 1.0;
            p.wave_hue = f.time * 0.1;
            p.wave_y = 0.05;
            p.wave_alpha = 1.0;
        },
        point: None,
    },
    Preset {
        name: "Golden Fountain",
        frame: |_, p| {
            p.dy = -0.003;
            p.decay = 0.945;
            p.tint = [1.0, 0.96, 0.85];
            p.wave_mode = 14;
            p.wave_span = 0.08;
            p.wave_hue = 0.07;
            p.wave_y = 0.05;
            p.wave_alpha = 1.0;
        },
        point: None,
    },
    Preset {
        name: "Volcano",
        frame: |f, p| {
            p.dy = 0.006;
            p.wrap = false;
            p.warp = 1.5;
            p.decay = 0.95;
            p.tint = [1.0, 0.85, 0.6];
            p.wave_mode = 14;
            p.wave_span = 0.1;
            p.wave_hue = 0.0;
            p.wave_y = 0.1;
            p.wave_alpha = 1.0;
            p.shapes[0].on = true;
            p.shapes[0].y = 0.0;
            p.shapes[0].rad = 0.15 + 0.12 * f.bass;
            p.shapes[0].color = [1.0, 0.3, 0.05];
            p.shapes[0].alpha = 0.3;
        },
        point: None,
    },
    Preset {
        name: "Fireflies",
        frame: |_, p| {
            p.zoom = 1.002;
            p.warp = 2.0;
            p.warp_speed = 0.5;
            p.decay = 0.965;
            p.tint = [0.95, 1.0, 0.8];
            p.wave_mode = 14;
            p.wave_span = 0.12;
            p.wave_hue = 0.15;
            p.wave_y = 0.3;
            p.wave_alpha = 0.8;
            p.mirror = 1;
        },
        point: None,
    },
    Preset {
        name: "Digital Rain",
        frame: |_, p| {
            p.dy = -0.003;
            p.warp = 0.0;
            p.decay = 0.93;
            p.tint = [0.7, 1.0, 0.75];
            p.wave_mode = 15;
            p.wave = [0.1, 1.0, 0.3];
            p.wave_alpha = 0.9;
        },
        point: None,
    },
    Preset {
        name: "Neon Rain",
        frame: |f, p| {
            p.dy = -0.004;
            p.warp = 0.3;
            p.decay = 0.945;
            p.wave_mode = 15;
            p.wave_span = 0.4;
            p.wave_hue = 0.55 + 0.1 * (f.time * 0.1).sin();
            p.wave_alpha = 0.9;
        },
        point: None,
    },
    Preset {
        name: "Rain Tunnel",
        frame: |f, p| {
            p.zoom = 1.035;
            p.rot = 0.01 * (f.time * 0.3).sin();
            p.decay = 0.955;
            p.wave_mode = 15;
            p.wave_span = 1.0;
            p.wave_hue = f.time * 0.05;
            p.wave_alpha = 0.6;
            p.mirror = 2;
        },
        point: None,
    },
    Preset {
        name: "Meteor Shower",
        frame: |f, p| {
            p.dx = -0.008;
            p.dy = -0.006;
            p.warp = 0.2;
            p.decay = 0.95;
            p.tint = [0.92, 0.95, 1.0];
            p.wave_mode = 15;
            p.wave_span = 0.15;
            p.wave_hue = 0.55;
            p.wave_alpha = 0.7;
            p.shapes[0].on = f.beat;
            p.shapes[0].rad = 0.5;
            p.shapes[0].color = [0.3, 0.4, 0.9];
            p.shapes[0].alpha = 0.25;
        },
        point: None,
    },
];

#[allow(dead_code)]
fn unused(_: &Features, _: &mut Params, _: &mut Point) {}
