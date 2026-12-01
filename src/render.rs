//! Software 2D renderer. Draws into a plain `0x00RRGGBB` framebuffer, so the same code feeds
//! the interactive window (minifb) and headless PNG snapshots. No GPU required.
//!
//! The report recommends wgpu/Bevy for the long-term renderer; this keeps the sim testable
//! anywhere and is deliberately isolated from `game` (it only reads the ECS world).

use crate::classes::*;
use crate::components::*;
use crate::game::*;
use crate::map::{Map, POST_RADIUS};
use crate::math::Vec2;

pub const TEAM_COLOR: [u32; 2] = [0x3C9DFF, 0xFF7A33];
const TEAM_BOLT: [u32; 2] = [0xB4DCFF, 0xFFD0A8];
const COL_VOID: u32 = 0x0D0F12;
const COL_NEUTRAL: u32 = 0x8A929E;
const HUD_BAR: u32 = 0x05070A;

/// Pixel buffer plus drawing primitives.
pub struct Framebuffer {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
}

pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xFF) as f32, ((b >> s) & 0xFF) as f32);
        (x + (y - x) * t) as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}

/// Fast integer alpha blend: `a` is 0..=256 (256 = fully `src`). Handles two channels per multiply.
#[inline(always)]
pub fn blend_u32(dst: u32, src: u32, a: u32) -> u32 {
    let rb = ((((src & 0x00FF_00FF) * a) + ((dst & 0x00FF_00FF) * (256 - a))) >> 8) & 0x00FF_00FF;
    let g = ((((src & 0x0000_FF00) * a) + ((dst & 0x0000_FF00) * (256 - a))) >> 8) & 0x0000_FF00;
    rb | g
}

#[inline(always)]
pub fn alpha256(a: f32) -> u32 {
    (a.clamp(0.0, 1.0) * 256.0) as u32
}

impl Framebuffer {
    pub fn new(w: usize, h: usize) -> Self {
        Framebuffer { w, h, px: vec![0; w * h] }
    }
    pub fn clear(&mut self, c: u32) {
        self.px.iter_mut().for_each(|p| *p = c);
    }
    #[inline]
    pub fn put(&mut self, x: i32, y: i32, c: u32) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            self.px[y as usize * self.w + x as usize] = c;
        }
    }
    fn blend_px(&mut self, x: i32, y: i32, c: u32, a: f32) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let i = y as usize * self.w + x as usize;
            self.px[i] = blend_u32(self.px[i], c, alpha256(a));
        }
    }
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        for yy in y.max(0)..(y + h).min(self.h as i32) {
            for xx in x.max(0)..(x + w).min(self.w as i32) {
                self.px[yy as usize * self.w + xx as usize] = c;
            }
        }
    }
    pub fn blend_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32, a: f32) {
        let a = alpha256(a);
        for yy in y.max(0)..(y + h).min(self.h as i32) {
            let row = yy as usize * self.w;
            for xx in x.max(0)..(x + w).min(self.w as i32) {
                let i = row + xx as usize;
                self.px[i] = blend_u32(self.px[i], c, a);
            }
        }
    }
    fn disc_with(&mut self, cx: f32, cy: f32, r_out: f32, r_in: f32, mut f: impl FnMut(&mut Self, i32, i32)) {
        let (o2, i2) = (r_out * r_out, r_in * r_in);
        for y in (cy - r_out).floor() as i32..=(cy + r_out).ceil() as i32 {
            for x in (cx - r_out).floor() as i32..=(cx + r_out).ceil() as i32 {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let d2 = dx * dx + dy * dy;
                if d2 <= o2 && d2 >= i2 {
                    f(self, x, y);
                }
            }
        }
    }
    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, c: u32) {
        self.disc_with(cx, cy, r, 0.0, |s, x, y| s.put(x, y, c));
    }
    pub fn blend_disc(&mut self, cx: f32, cy: f32, r: f32, c: u32, a: f32) {
        self.disc_with(cx, cy, r, 0.0, |s, x, y| s.blend_px(x, y, c, a));
    }
    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, thick: f32, c: u32) {
        self.disc_with(cx, cy, r, (r - thick).max(0.0), |s, x, y| s.put(x, y, c));
    }
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: u32) {
        let (mut x, mut y) = (x0.round() as i32, y0.round() as i32);
        let (xe, ye) = (x1.round() as i32, y1.round() as i32);
        let (dx, dy) = ((xe - x).abs(), -(ye - y).abs());
        let (sx, sy) = (if x < xe { 1 } else { -1 }, if y < ye { 1 } else { -1 });
        let mut err = dx + dy;
        loop {
            self.put(x, y, c);
            if x == xe && y == ye {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    pub fn text_width(s: &str, scale: i32) -> i32 {
        s.chars().count() as i32 * 4 * scale - scale
    }
    pub fn text(&mut self, x: i32, y: i32, s: &str, scale: i32, c: u32) {
        let mut cx = x;
        for ch in s.chars() {
            if let Some(rows) = glyph(ch.to_ascii_uppercase()) {
                for (ry, row) in rows.iter().enumerate() {
                    for (rx, b) in row.bytes().enumerate() {
                        if b == b'#' {
                            self.rect(cx + rx as i32 * scale, y + ry as i32 * scale, scale, scale, c);
                        }
                    }
                }
            }
            cx += 4 * scale;
        }
    }
    /// Text with a dark drop shadow, for legibility over the map.
    pub fn text_shadow(&mut self, x: i32, y: i32, s: &str, scale: i32, c: u32) {
        self.text(x + scale, y + scale, s, scale, 0x000000);
        self.text(x, y, s, scale, c);
    }
    pub fn text_center(&mut self, cx: i32, y: i32, s: &str, scale: i32, c: u32) {
        let w = Self::text_width(s, scale);
        self.text_shadow(cx - w / 2, y, s, scale, c);
    }
}

/// 3x5 pixel font, upper-case only.
fn glyph(c: char) -> Option<[&'static str; 5]> {
    Some(match c {
        '0' => ["###", "#.#", "#.#", "#.#", "###"],
        '1' => [".#.", "##.", ".#.", ".#.", "###"],
        '2' => ["###", "..#", "###", "#..", "###"],
        '3' => ["###", "..#", "###", "..#", "###"],
        '4' => ["#.#", "#.#", "###", "..#", "..#"],
        '5' => ["###", "#..", "###", "..#", "###"],
        '6' => ["###", "#..", "###", "#.#", "###"],
        '7' => ["###", "..#", "..#", ".#.", ".#."],
        '8' => ["###", "#.#", "###", "#.#", "###"],
        '9' => ["###", "#.#", "###", "..#", "###"],
        'A' => [".#.", "#.#", "###", "#.#", "#.#"],
        'B' => ["##.", "#.#", "##.", "#.#", "##."],
        'C' => ["###", "#..", "#..", "#..", "###"],
        'D' => ["##.", "#.#", "#.#", "#.#", "##."],
        'E' => ["###", "#..", "##.", "#..", "###"],
        'F' => ["###", "#..", "##.", "#..", "#.."],
        'G' => ["###", "#..", "#.#", "#.#", "###"],
        'H' => ["#.#", "#.#", "###", "#.#", "#.#"],
        'I' => ["###", ".#.", ".#.", ".#.", "###"],
        'J' => ["..#", "..#", "..#", "#.#", "###"],
        'K' => ["#.#", "#.#", "##.", "#.#", "#.#"],
        'L' => ["#..", "#..", "#..", "#..", "###"],
        'M' => ["#.#", "###", "###", "#.#", "#.#"],
        'N' => ["##.", "#.#", "#.#", "#.#", "#.#"],
        'O' => ["###", "#.#", "#.#", "#.#", "###"],
        'P' => ["###", "#.#", "###", "#..", "#.."],
        'Q' => ["###", "#.#", "#.#", "###", "..#"],
        'R' => ["###", "#.#", "##.", "#.#", "#.#"],
        'S' => ["###", "#..", "###", "..#", "###"],
        'T' => ["###", ".#.", ".#.", ".#.", ".#."],
        'U' => ["#.#", "#.#", "#.#", "#.#", "###"],
        'V' => ["#.#", "#.#", "#.#", "#.#", ".#."],
        'W' => ["#.#", "#.#", "###", "###", "#.#"],
        'X' => ["#.#", "#.#", ".#.", "#.#", "#.#"],
        'Y' => ["#.#", "#.#", ".#.", ".#.", ".#."],
        'Z' => ["###", "..#", ".#.", "#..", "###"],
        ':' => ["...", ".#.", "...", ".#.", "..."],
        '/' => ["..#", "..#", ".#.", "#..", "#.."],
        '-' => ["...", "...", "###", "...", "..."],
        '.' => ["...", "...", "...", "...", ".#."],
        '+' => ["...", ".#.", "###", ".#.", "..."],
        '!' => [".#.", ".#.", ".#.", "...", ".#."],
        '%' => ["#.#", "..#", ".#.", "#..", "#.#"],
        '[' => ["##.", "#..", "#..", "#..", "##."],
        ']' => [".##", "..#", "..#", "..#", ".##"],
        ' ' => ["...", "...", "...", "...", "..."],
        _ => return None,
    })
}

/// World <-> screen transform. `offset` is the world position of the screen's top-left pixel.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub offset: Vec2,
    pub scale: f32,
}

const HUD_TOP: f32 = 30.0;
const HUD_BOTTOM: f32 = 30.0;

impl View {
    /// Whole map visible, centred between the HUD bars.
    pub fn fit(map: &Map, w: usize, h: usize) -> View {
        let avail_h = h as f32 - HUD_TOP - HUD_BOTTOM;
        let scale = (w as f32 / map.w as f32).min(avail_h / map.h as f32);
        let sx = (w as f32 - map.w as f32 * scale) / 2.0;
        let sy = HUD_TOP + (avail_h - map.h as f32 * scale) / 2.0;
        View { offset: Vec2::new(-sx / scale, -sy / scale), scale }
    }
    /// Zoomed camera centred on a world point.
    pub fn follow(centre: Vec2, scale: f32, w: usize, h: usize) -> View {
        View { offset: Vec2::new(centre.x - w as f32 / 2.0 / scale, centre.y - h as f32 / 2.0 / scale), scale }
    }
    pub fn to_screen(&self, p: Vec2) -> (f32, f32) {
        ((p.x - self.offset.x) * self.scale, (p.y - self.offset.y) * self.scale)
    }
    pub fn to_world(&self, sx: f32, sy: f32) -> Vec2 {
        Vec2::new(sx / self.scale + self.offset.x, sy / self.scale + self.offset.y)
    }
}

pub fn draw_world(fb: &mut Framebuffer, game: &Game, view: &View) {
    fb.clear(COL_VOID);
    let map = &game.map;
    let s = view.scale;

    // --- terrain
    for ty in 0..map.h {
        for tx in 0..map.w {
            let (x0, y0) = view.to_screen(Vec2::new(tx as f32, ty as f32));
            let (x1, y1) = view.to_screen(Vec2::new(tx as f32 + 1.0, ty as f32 + 1.0));
            let (xi0, yi0, xi1, yi1) = (x0.floor() as i32, y0.floor() as i32, x1.floor() as i32, y1.floor() as i32);
            if xi1 < 0 || yi1 < 0 || xi0 >= fb.w as i32 || yi0 >= fb.h as i32 {
                continue;
            }
            if map.is_solid(tx as i32, ty as i32) {
                fb.rect(xi0, yi0, xi1 - xi0, yi1 - yi0, 0x58616D);
                if !map.is_solid(tx as i32, ty as i32 + 1) {
                    let lip = ((yi1 - yi0) / 4).max(1);
                    fb.rect(xi0, yi1 - lip, xi1 - xi0, lip, 0x363D47);
                }
            } else {
                let c = if (tx + ty) & 1 == 0 { 0x20252C } else { 0x1D2228 };
                fb.rect(xi0, yi0, xi1 - xi0, yi1 - yi0, c);
            }
        }
    }

    // --- command posts
    for (i, def) in map.posts.iter().enumerate() {
        let st = &game.posts[i];
        let (cx, cy) = view.to_screen(def.pos);
        let team = if st.control < 0.0 { 0 } else { 1 };
        let col = mix(COL_NEUTRAL, TEAM_COLOR[team], st.control.abs());
        fb.blend_disc(cx, cy, POST_RADIUS * s, col, 0.10 + 0.10 * st.control.abs());
        fb.ring(cx, cy, POST_RADIUS * s, 2.0, col);
        fb.disc(cx, cy, 1.3 * s, mix(0x15181D, col, 0.35 + 0.65 * st.control.abs()));
        fb.ring(cx, cy, 1.3 * s, 1.5, col);
        let label = def.id.to_string();
        fb.text_center(cx as i32, cy as i32 - 5, &label, 2, 0xFFFFFF);
        if st.occupants[0] > 0 && st.occupants[1] > 0 {
            fb.ring(cx, cy, POST_RADIUS * s + 3.0, 1.5, 0xFFE066); // contested
        }
    }

    // --- vehicles
    for (_, (p, v)) in game.world.query::<(&Position, &Vehicle)>().iter() {
        let (x, y) = view.to_screen(p.0);
        let c = if v.hp <= 0.0 { 0x555555 } else { TEAM_COLOR[v.team as usize] };
        let r = 1.5 * s;
        fb.rect((x - r) as i32, (y - r * 0.7) as i32, (r * 2.0) as i32, (r * 1.4) as i32, c);
        if v.hp > 0.0 {
            let t = Vec2::from_angle(v.turret_yaw);
            fb.line(x, y, x + t.x * r * 1.6, y + t.y * r * 1.6, 0xFFFFFF);
        }
    }

    // --- mines, projectiles
    for (_, (p, m)) in game.world.query::<(&Position, &Mine)>().iter() {
        let (x, y) = view.to_screen(p.0);
        let c = if m.arm > 0.0 { 0x777777 } else { TEAM_COLOR[m.team as usize] };
        fb.rect(x as i32 - 2, y as i32 - 2, 5, 5, c);
    }
    for (_, (p, v, pr)) in game.world.query::<(&Position, &Velocity, &Projectile)>().iter() {
        let (x0, y0) = view.to_screen(p.0);
        if pr.splash > 0.0 {
            fb.disc(x0, y0, 2.5, 0xFFE066);
        } else {
            let (x1, y1) = view.to_screen(p.0 - v.0 * 0.035);
            fb.line(x0, y0, x1, y1, TEAM_BOLT[pr.team as usize]);
        }
    }

    // --- units
    for (e, (p, f, t, hp, c, life, st)) in game.world.query::<(&Position, &Facing, &Team, &Health, &Class, &Life, &Status)>().iter() {
        if !matches!(life, Life::Alive) {
            continue;
        }
        let (x, y) = view.to_screen(p.0);
        let r = (UNIT_RADIUS * s * 1.25).max(3.0);
        let base = TEAM_COLOR[t.0 as usize];
        let col = if st.cloak > 0.0 { mix(0x20252C, base, 0.3) } else { base };
        fb.disc(x, y, r, col);
        let d = Vec2::from_angle(f.0);
        fb.line(x, y, x + d.x * (r + s * 0.6), y + d.y * (r + s * 0.6), 0xFFFFFF);
        if def(c.0).unlock > 0 {
            fb.ring(x, y, r, 1.0, 0xFFE066); // special-class marker
        }
        if st.shield > 0.0 {
            fb.ring(x, y, r + 3.0, 1.5, 0x66FFF0);
        }
        if game.player == Some(e) {
            fb.ring(x, y, r + 4.0, 1.5, 0xFFFFFF);
        }
        if hp.cur < hp.max {
            let w = (r * 2.0) as i32 + 2;
            let (bx, by) = (x as i32 - w / 2, y as i32 - r as i32 - 5);
            fb.rect(bx, by, w, 2, 0x300000);
            fb.rect(bx, by, (w as f32 * (hp.cur / hp.max).max(0.0)) as i32, 2, mix(0xFF3030, 0x40FF60, hp.cur / hp.max));
        }
    }
}

/// HUD overlay. `feed` is a list of (text, colour) lines shown top-left, newest last.
pub fn draw_hud(fb: &mut Framebuffer, game: &Game, feed: &[(String, u32)], player: Option<hecs::Entity>) {
    let w = fb.w as i32;
    let h = fb.h as i32;
    fb.rect(0, 0, w, HUD_TOP as i32, HUD_BAR);
    fb.rect(0, h - HUD_BOTTOM as i32, w, HUD_BOTTOM as i32, HUD_BAR);

    // tickets
    let max = game.config.tickets.max(1) as f32;
    let bar_w = (w / 2 - 110).max(50);
    for t in 0..2usize {
        let n = game.tickets[t].max(0);
        let frac = n as f32 / max;
        let label = format!("{} {}", TEAM_NAMES[t].to_uppercase(), n);
        if t == 0 {
            fb.text(8, 4, &label, 2, TEAM_COLOR[0]);
            fb.rect(8, 20, bar_w, 5, 0x1A1F26);
            fb.rect(8, 20, (bar_w as f32 * frac) as i32, 5, TEAM_COLOR[0]);
        } else {
            let tw = Framebuffer::text_width(&label, 2);
            fb.text(w - 8 - tw, 4, &label, 2, TEAM_COLOR[1]);
            fb.rect(w - 8 - bar_w, 20, bar_w, 5, 0x1A1F26);
            let fw = (bar_w as f32 * frac) as i32;
            fb.rect(w - 8 - fw, 20, fw, 5, TEAM_COLOR[1]);
        }
    }
    let secs = game.time as u32;
    fb.text_center(w / 2, 4, &format!("{:02}:{:02}", secs / 60, secs % 60), 3, 0xFFFFFF);

    if let Some((team, held)) = game.domination {
        let left = (game.config.domination_secs - held).max(0.0);
        let msg = format!("{} HOLD ALL POSTS: {:.0}", TEAM_NAMES[team as usize].to_uppercase(), left);
        fb.text_center(w / 2, HUD_TOP as i32 + 6, &msg, 2, TEAM_COLOR[team as usize]);
    }

    for (i, (line, col)) in feed.iter().enumerate() {
        fb.text_shadow(8, HUD_TOP as i32 + 6 + i as i32 * 12, line, 2, *col);
    }

    // player panel
    let by = h - HUD_BOTTOM as i32 + 4;
    if let Some(pe) = player {
        let world = &game.world;
        if let (Ok(team), Ok(hp), Ok(class), Ok(life), Ok(score), Ok(lo)) = (
            world.get::<&Team>(pe),
            world.get::<&Health>(pe),
            world.get::<&Class>(pe),
            world.get::<&Life>(pe),
            world.get::<&Score>(pe),
            world.get::<&Loadout>(pe),
        )
        {
            let status = match *life {
                Life::Alive => format!("{} {:.0}/{:.0}  {}  {} PTS", def(class.0).name.to_uppercase(), hp.cur.max(0.0), hp.max, rank_name(score.points).to_uppercase(), score.points),
                Life::Seated { .. } => format!("{} - DRIVING", def(class.0).name.to_uppercase()),
                Life::Dead { timer } => format!("DOWN - RESPAWN IN {:.0}", timer.ceil()),
            };
            fb.text(8, by, &status, 2, 0xFFFFFF);
            let mut x = w - 8;
            for (i, c) in roster(team.0).iter().enumerate().rev() {
                let d = def(*c);
                let unlocked = score.points >= d.unlock;
                let label = if unlocked { format!("{} {}", i + 1, d.name.to_uppercase()) } else { format!("{} {} [{}]", i + 1, d.name.to_uppercase(), d.unlock) };
                let col = if lo.next == *c { 0xFFE066 } else if unlocked { 0x9AA3AF } else { 0x4B525C };
                x -= Framebuffer::text_width(&label, 1) + 8;
                fb.text(x, by + 2, &label, 1, col);
            }
        }
    } else {
        fb.text(8, by, "SPECTATING", 2, 0x9AA3AF);
    }

    if let Some(o) = game.outcome {
        let who = match o.winner {
            Some(t) => format!("{} WINS", TEAM_NAMES[t as usize].to_uppercase()),
            None => "DRAW".to_string(),
        };
        let col = o.winner.map_or(0xFFFFFF, |t| TEAM_COLOR[t as usize]);
        fb.blend_rect(0, h / 2 - 40, w, 80, 0x000000, 0.7);
        fb.text_center(w / 2, h / 2 - 28, &who, 5, col);
        let why = match o.reason {
            EndReason::TicketsDepleted => "REINFORCEMENTS DEPLETED",
            EndReason::Domination => "ALL COMMAND POSTS HELD",
            EndReason::TimeLimit => "TIME LIMIT",
        };
        fb.text_center(w / 2, h / 2 + 12, why, 2, 0xCCCCCC);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_endpoints() {
        assert_eq!(mix(0x000000, 0xFFFFFF, 0.0), 0x000000);
        assert_eq!(mix(0x000000, 0xFFFFFF, 1.0), 0xFFFFFF);
    }

    #[test]
    fn view_round_trip() {
        let map = crate::map::Map::parse(DEFAULT_MAP).unwrap();
        let v = View::fit(&map, 1040, 700);
        let p = Vec2::new(20.0, 30.0);
        let (sx, sy) = v.to_screen(p);
        let q = v.to_world(sx, sy);
        assert!(p.dist(q) < 1e-3);
    }

    #[test]
    fn every_ascii_label_has_a_glyph() {
        for c in "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789:/-.+!%[] ".chars() {
            assert!(glyph(c).is_some(), "{c}");
        }
    }

    #[test]
    fn drawing_does_not_panic_offscreen() {
        let mut fb = Framebuffer::new(50, 50);
        fb.disc(-30.0, -30.0, 10.0, 1);
        fb.line(-100.0, -100.0, 200.0, 200.0, 2);
        fb.text(40, 40, "HELLO", 3, 3);
    }
}
