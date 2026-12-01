//! First/third-person HUD drawn over the 3D view.

use hecs::Entity;

use crate::classes::*;
use crate::components::*;
use crate::game::*;
use crate::gfx::Camera;
use crate::math::{angle_diff, Vec2, Vec3};
use crate::render::{mix, Framebuffer, TEAM_COLOR};

/// Transient HUD state owned by the frontend.
#[derive(Default)]
pub struct HudState {
    /// (text, colour, seconds left)
    pub feed: Vec<(String, u32, f32)>,
    pub hit_marker: f32,
    pub hit_head: bool,
    /// (world bearing towards the attacker in radians, seconds left)
    pub damage_marks: Vec<(f32, f32)>,
    pub killer: Option<String>,
    pub spawn_post: Option<usize>,
    pub paused: bool,
    /// Seconds the controls help stays visible.
    pub help: f32,
    /// 0..1: how far zoomed in the player is (drives the scope reticle).
    pub zoom: f32,
}

const FEED_MAX: usize = 7;

impl HudState {
    pub fn push_feed(&mut self, text: String, colour: u32) {
        self.feed.push((text, colour, 6.0));
        if self.feed.len() > FEED_MAX {
            self.feed.remove(0);
        }
    }

    pub fn tick(&mut self, dt: f32) {
        self.hit_marker = (self.hit_marker - dt).max(0.0);
        self.help = (self.help - dt).max(0.0);
        for f in self.feed.iter_mut() {
            f.2 -= dt;
        }
        self.feed.retain(|f| f.2 > 0.0);
        for d in self.damage_marks.iter_mut() {
            d.1 -= dt;
        }
        self.damage_marks.retain(|d| d.1 > 0.0);
    }
}

/// Is an enemy (unit or vehicle) under the crosshair within `range`, with a clear line?
pub fn enemy_in_sights(game: &Game, origin: Vec3, dir: Vec3, range: f32, my_team: u8) -> bool {
    let dist_to_ray = |c: Vec3| {
        let t = (c - origin).dot(dir);
        (t > 0.0 && t < range).then(|| ((origin + dir * t).dist(c), t))
    };
    let clear = |t: f32| game.map.ray_hit(origin, origin + dir * t).is_none();
    for (_, (p, b, t, l)) in game.world.query::<(&Position, &Body, &Team, &Life)>().iter() {
        if t.0 != my_team && matches!(l, Life::Alive) {
            if let Some((d, tt)) = dist_to_ray(Vec3::from_xy(p.0, b.z + 0.9)) {
                if d < 0.65 && clear((tt - 0.5).max(0.1)) {
                    return true;
                }
            }
        }
    }
    for (_, (p, b, v)) in game.world.query::<(&Position, &Body, &Vehicle)>().iter() {
        if v.team != my_team && v.hp > 0.0 {
            if let Some((d, tt)) = dist_to_ray(Vec3::from_xy(p.0, b.z + HOVER_TANK.hover + 0.9)) {
                if d < 1.8 && clear((tt - 1.5).max(0.1)) {
                    return true;
                }
            }
        }
    }
    false
}

/// The nearest free, intact vehicle within boarding reach of `pos`.
pub fn boardable_vehicle(game: &Game, pos: Vec2) -> Option<Entity> {
    game.world
        .query::<(&Position, &Vehicle)>()
        .iter()
        .filter(|(_, (p, v))| v.hp > 0.0 && v.driver.is_none() && p.0.dist(pos) - HOVER_TANK.radius <= 3.0)
        .min_by(|a, b| a.1 .0 .0.dist(pos).total_cmp(&b.1 .0 .0.dist(pos)))
        .map(|(e, _)| e)
}

pub fn draw_hud(fb: &mut Framebuffer, game: &Game, cam: &Camera, st: &HudState, player: Option<Entity>) {
    let (w, h) = (fb.w as i32, fb.h as i32);
    let p = (w / 480).max(1);
    let world = &game.world;

    let view_team = player.and_then(|e| game.team_of(e)).unwrap_or(0);
    let life = player.and_then(|e| world.get::<&Life>(e).ok().map(|l| *l));
    let seated_in = match life {
        Some(Life::Seated { vehicle }) => Some(vehicle),
        _ => None,
    };

    draw_top_bar(fb, game, p);
    draw_post_markers(fb, game, cam, p);
    draw_friend_markers(fb, game, cam, view_team, player, p);
    draw_radar(fb, game, cam, view_team, player, p);

    for (i, (line, col, left)) in st.feed.iter().enumerate() {
        let fade = left.min(1.0);
        fb.text_shadow(4 * p, 16 * p + i as i32 * 7 * p, line, p, mix(0x000000, *col, 0.4 + 0.6 * fade));
    }

    if let Some((team, held)) = game.domination {
        let left = (game.config.domination_secs - held).max(0.0);
        let msg = format!("{} HOLD ALL POSTS: {:.0}", TEAM_NAMES[team as usize].to_uppercase(), left);
        fb.text_center(w / 2, 16 * p, &msg, p, TEAM_COLOR[team as usize]);
    }

    let alive = matches!(life, Some(Life::Alive) | Some(Life::Seated { .. }));
    if alive || player.is_none() {
        draw_crosshair(fb, game, cam, view_team, seated_in.is_some(), st, p);
        draw_damage_marks(fb, cam, st, p);
    }
    if let Some(pe) = player {
        draw_status(fb, game, pe, seated_in, p);
        if matches!(life, Some(Life::Alive)) {
            if let Some(pos) = world.get::<&Position>(pe).ok().map(|x| x.0) {
                if boardable_vehicle(game, pos).is_some() {
                    fb.text_center(w / 2, h - 40 * p, "E - ENTER HOVER TANK", p, 0xFFE066);
                }
            }
        }
        if let Some(Life::Dead { timer }) = life {
            draw_death_screen(fb, game, pe, timer, st, p);
        }
    }

    if st.help > 0.0 && player.is_some() {
        let c = mix(0x000000, 0xFFFFFF, 0.3 + 0.7 * st.help.min(1.0));
        fb.text_center(w / 2, h - 50 * p, "WASD MOVE  MOUSE LOOK  LMB FIRE  RMB ABILITY  F ROLL  R RELOAD  E TANK  MMB ZOOM  V CAMERA  1-7 CLASS", p, c);
    }

    if let Some(o) = game.outcome {
        let who = match o.winner {
            Some(t) => format!("{} WINS", TEAM_NAMES[t as usize].to_uppercase()),
            None => "DRAW".to_string(),
        };
        let col = o.winner.map_or(0xFFFFFF, |t| TEAM_COLOR[t as usize]);
        fb.blend_rect(0, h / 2 - 22 * p, w, 52 * p, 0x000000, 0.7);
        fb.text_center(w / 2, h / 2 - 16 * p, &who, p * 3, col);
        let why = match o.reason {
            EndReason::TicketsDepleted => "REINFORCEMENTS DEPLETED",
            EndReason::Domination => "ALL COMMAND POSTS HELD",
            EndReason::TimeLimit => "TIME LIMIT",
        };
        fb.text_center(w / 2, h / 2 + 4 * p, why, p, 0xCCCCCC);
        fb.text_center(w / 2, h / 2 + 14 * p, "PRESS R FOR A NEW MATCH", p, 0xFFFFFF);
    }
    if st.paused {
        fb.blend_rect(0, 0, w, h, 0x000000, 0.55);
        fb.text_center(w / 2, h / 2 - 12 * p, "PAUSED", p * 3, 0xFFFFFF);
        fb.text_center(w / 2, h / 2 + 4 * p, "CLICK TO RESUME   ESC AGAIN TO QUIT", p, 0xCCCCCC);
    }
}

fn draw_top_bar(fb: &mut Framebuffer, game: &Game, p: i32) {
    let w = fb.w as i32;
    fb.blend_rect(0, 0, w, 13 * p, 0x000000, 0.5);
    let max = game.config.tickets.max(1) as f32;
    let bar_w = (w / 2 - 60 * p).max(40);
    for t in 0..2usize {
        let n = game.tickets[t].max(0);
        let label = format!("{} {}", TEAM_NAMES[t].to_uppercase(), n);
        let frac = n as f32 / max;
        if t == 0 {
            fb.text(4 * p, 2 * p, &label, p, TEAM_COLOR[0]);
            fb.rect(4 * p, 9 * p, bar_w, 2 * p, 0x1A1F26);
            fb.rect(4 * p, 9 * p, (bar_w as f32 * frac) as i32, 2 * p, TEAM_COLOR[0]);
        } else {
            let tw = Framebuffer::text_width(&label, p);
            fb.text(w - 4 * p - tw, 2 * p, &label, p, TEAM_COLOR[1]);
            fb.rect(w - 4 * p - bar_w, 9 * p, bar_w, 2 * p, 0x1A1F26);
            let fw = (bar_w as f32 * frac) as i32;
            fb.rect(w - 4 * p - fw, 9 * p, fw, 2 * p, TEAM_COLOR[1]);
        }
    }
    let secs = game.time as u32;
    fb.text_center(w / 2, 2 * p, &format!("{:02}:{:02}", secs / 60, secs % 60), p * 2, 0xFFFFFF);
}

fn draw_post_markers(fb: &mut Framebuffer, game: &Game, cam: &Camera, p: i32) {
    let pf = p as f32;
    for (i, def) in game.map.posts.iter().enumerate() {
        let st = &game.posts[i];
        let Some((sx, sy, _)) = cam.to_screen(Vec3::new(def.pos.x, def.pos.y, 8.0)) else { continue };
        let sx = sx.clamp(10.0 * pf, fb.w as f32 - 10.0 * pf);
        let sy = sy.clamp(24.0 * pf, fb.h as f32 - 40.0 * pf);
        let team = if st.control < 0.0 { 0 } else { 1 };
        let col = mix(0xA0A8B4, TEAM_COLOR[team], st.control.abs());
        let dist = Vec2::new(cam.pos.x, cam.pos.y).dist(def.pos);
        fb.disc(sx, sy, 6.0 * pf, 0x0A0C10);
        fb.ring(sx, sy, 6.0 * pf, 1.5 * pf, col);
        fb.text_center(sx as i32, sy as i32 - 3 * p, &def.id.to_string(), p, 0xFFFFFF);
        let (bw, bx, by) = (16 * p, sx as i32 - 8 * p, sy as i32 + 8 * p);
        fb.rect(bx, by, bw, 2 * p, 0x14181E);
        fb.rect(bx, by, (bw as f32 * st.control.abs()) as i32, 2 * p, col);
        if st.occupants[0] > 0 && st.occupants[1] > 0 {
            fb.ring(sx, sy, 7.5 * pf, pf, 0xFFE066);
        }
        fb.text_center(sx as i32, by + 3 * p, &format!("{:.0}M", dist), p, 0xDDDDDD);
    }
}

fn draw_friend_markers(fb: &mut Framebuffer, game: &Game, cam: &Camera, team: u8, me: Option<Entity>, p: i32) {
    let pf = p as f32;
    // enemies revealed by *my* sensor pulse show through walls (not shared with team)
    for (_, (pos, body, t, l, st)) in game.world.query::<(&Position, &Body, &Team, &Life, &Status)>().iter() {
        if t.0 == team || !matches!(l, Life::Alive) || st.spotted <= 0.0 || st.spotted_by != me {
            continue;
        }
        if let Some((sx, sy, _)) = cam.to_screen(Vec3::from_xy(pos.0, body.z + 2.3)) {
            let col = if (st.spotted * 6.0) as i32 % 2 == 0 || st.spotted > 1.5 { 0xFF4040 } else { 0x802020 };
            fb.disc(sx, sy, 2.2 * pf, col);
            fb.rect(sx as i32 - p / 2, sy as i32 + 2 * p, p, 3 * p, col);
        }
    }
    for (e, (pos, body, t, l)) in game.world.query::<(&Position, &Body, &Team, &Life)>().iter() {
        if t.0 != team || !matches!(l, Life::Alive) || me == Some(e) {
            continue;
        }
        let pt = Vec3::from_xy(pos.0, body.z + 2.15);
        if (pt - cam.pos).len() > 55.0 {
            continue;
        }
        if let Some((sx, sy, _)) = cam.to_screen(pt) {
            fb.disc(sx, sy, 1.6 * pf, TEAM_COLOR[team as usize]);
            fb.disc(sx, sy + 2.2 * pf, pf, TEAM_COLOR[team as usize]);
        }
    }
    for (_, (pos, body, v)) in game.world.query::<(&Position, &Body, &Vehicle)>().iter() {
        if v.hp <= 0.0 || (v.team != team && v.driver.is_none()) {
            continue;
        }
        if let Some((sx, sy, _)) = cam.to_screen(Vec3::from_xy(pos.0, body.z + HOVER_TANK.hover + 3.2)) {
            let col = TEAM_COLOR[v.team as usize];
            fb.rect(sx as i32 - 3 * p, sy as i32 - p, 6 * p, 2 * p, col);
            let frac = (v.hp / v.max_hp).clamp(0.0, 1.0);
            fb.rect(sx as i32 - 4 * p, sy as i32 + 2 * p, 8 * p, p, 0x14181E);
            fb.rect(sx as i32 - 4 * p, sy as i32 + 2 * p, (8.0 * pf * frac) as i32, p, col);
        }
    }
}

fn draw_radar(fb: &mut Framebuffer, game: &Game, cam: &Camera, team: u8, me: Option<Entity>, p: i32) {
    let r = 36 * p;
    let (cx, cy) = (6 * p + r, fb.h as i32 - 6 * p - r);
    let range = if game.map.w > 150 { 85.0f32 } else { 48.0f32 };
    let scale = r as f32 / range;
    let (f, rt) = (Vec2::new(cam.yaw.cos(), cam.yaw.sin()), Vec2::new(-cam.yaw.sin(), cam.yaw.cos()));
    let origin = Vec2::new(cam.pos.x, cam.pos.y);
    let to_radar = |wp: Vec2| {
        let d = wp - origin;
        (d.dot(rt) * scale, -d.dot(f) * scale)
    };

    // terrain: sample the map once per radar cell
    let cell = p.max(1);
    let mut y = -r;
    while y < r {
        let mut x = -r;
        while x < r {
            if x * x + y * y <= r * r {
                let wp = origin + f * (-(y as f32) / scale) + rt * (x as f32 / scale);
                let (tx, ty) = (wp.x.floor() as i32, wp.y.floor() as i32);
                let col = if !game.map.is_solid(tx, ty) {
                    0x141A20
                } else if game.map.tile_top(tx, ty) > 2.0 {
                    0x6A727C
                } else {
                    0x3C5066
                };
                fb.rect(cx + x, cy + y, cell, cell, col);
            }
            x += cell;
        }
        y += cell;
    }
    fb.ring(cx as f32, cy as f32, r as f32, p as f32, 0x4A5262);

    let clamp = |dx: f32, dy: f32| {
        let l = (dx * dx + dy * dy).sqrt();
        let lim = (r - 3 * p) as f32;
        if l > lim {
            (dx * lim / l, dy * lim / l)
        } else {
            (dx, dy)
        }
    };

    for (i, def) in game.map.posts.iter().enumerate() {
        let st = &game.posts[i];
        let (dx, dy) = clamp(to_radar(def.pos).0, to_radar(def.pos).1);
        let t = if st.control < 0.0 { 0 } else { 1 };
        let col = mix(0xA0A8B4, TEAM_COLOR[t], st.control.abs());
        fb.rect(cx + dx as i32 - 3 * p, cy + dy as i32 - 3 * p, 6 * p, 6 * p, col);
        fb.text_center(cx + dx as i32, cy + dy as i32 - 2 * p, &def.id.to_string(), p, 0x000000);
    }
    for (_, (pos, pk)) in game.world.query::<(&Position, &Pickup)>().iter() {
        let (dx, dy) = to_radar(pos.0);
        if dx * dx + dy * dy < (r * r) as f32 {
            let col = if pk.kind == PickupKind::Health { 0x60FF90 } else { 0xFFD060 };
            fb.rect(cx + dx as i32 - p, cy + dy as i32 - p, 2 * p, 2 * p, col);
        }
    }
    for (_, (pos, t, l, st)) in game.world.query::<(&Position, &Team, &Life, &Status)>().iter() {
        let sensed = st.spotted > 0.0 && st.spotted_by == me;
        if !matches!(l, Life::Alive) || (t.0 != team && pos.0.dist(origin) > 34.0 && !sensed) {
            continue;
        }
        let (dx, dy) = to_radar(pos.0);
        if dx * dx + dy * dy < (r * r) as f32 {
            let col = if t.0 == team { TEAM_COLOR[team as usize] } else { 0xFF4040 };
            fb.disc(cx as f32 + dx, cy as f32 + dy, 1.5 * p as f32, col);
        }
    }
    for (_, (pos, v)) in game.world.query::<(&Position, &Vehicle)>().iter() {
        if v.hp <= 0.0 {
            continue;
        }
        let (dx, dy) = to_radar(pos.0);
        if dx * dx + dy * dy < (r * r) as f32 {
            fb.rect(cx + dx as i32 - 2 * p, cy + dy as i32 - 2 * p, 4 * p, 4 * p, TEAM_COLOR[v.team as usize]);
        }
    }
    for a in [-0.9f32, 0.9] {
        fb.line(cx as f32, cy as f32, cx as f32 + a.sin() * r as f32, cy as f32 - a.cos() * r as f32, 0x30384A);
    }
    let pf = p as f32;
    fb.line(cx as f32, cy as f32 - 3.0 * pf, cx as f32 - 2.0 * pf, cy as f32 + 2.0 * pf, 0xFFFFFF);
    fb.line(cx as f32, cy as f32 - 3.0 * pf, cx as f32 + 2.0 * pf, cy as f32 + 2.0 * pf, 0xFFFFFF);
}

fn draw_crosshair(fb: &mut Framebuffer, game: &Game, cam: &Camera, team: u8, in_vehicle: bool, st: &HudState, p: i32) {
    let (cx, cy) = (fb.w as i32 / 2, fb.h as i32 / 2);
    let col = if enemy_in_sights(game, cam.pos, cam.fwd, 70.0, team) { 0xFF3030 } else { 0xFFFFFF };
    if st.zoom > 0.3 {
        // scoped: fine long cross-hairs with a centre gap, and a darkened rim
        let a = (st.zoom.min(1.0) * 0.9).min(0.9);
        let (long, gap) = (fb.w as i32 / 3, 4 * p);
        fb.rect(cx - long, cy, long - gap, 1, 0x101010);
        fb.rect(cx + gap, cy, long - gap, 1, 0x101010);
        fb.rect(cx, cy - long / 2, 1, long / 2 - gap, 0x101010);
        fb.rect(cx, cy + gap, 1, long / 2 - gap, 0x101010);
        fb.ring(cx as f32, cy as f32, (fb.h as i32 / 2 - 6) as f32 * 1.0, 3.0 * p as f32 * a, 0x000000);
        fb.rect(cx - 1, cy - 1, 3, 3, col);
        return;
    }
    let (gap, len) = (3 * p, 4 * p);
    if in_vehicle {
        fb.ring(cx as f32, cy as f32, (7 * p) as f32, p as f32, col);
    }
    fb.rect(cx - gap - len, cy, len, p, col);
    fb.rect(cx + gap, cy, len, p, col);
    fb.rect(cx, cy - gap - len, p, len, col);
    fb.rect(cx, cy + gap, p, len, col);
    if st.hit_marker > 0.0 {
        let c = if st.hit_head { 0xFF3030 } else { 0xFFFFFF };
        let (a, b) = ((5 * p) as f32, (9 * p) as f32);
        for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            fb.line(cx as f32 + sx * a, cy as f32 + sy * a, cx as f32 + sx * b, cy as f32 + sy * b, c);
        }
    }
}

fn draw_damage_marks(fb: &mut Framebuffer, cam: &Camera, st: &HudState, p: i32) {
    let (cx, cy) = (fb.w as f32 / 2.0, fb.h as f32 / 2.0);
    for (bearing, left) in &st.damage_marks {
        let rel = angle_diff(cam.yaw, *bearing);
        let a = (left / 1.2).min(1.0);
        for k in -2..=2 {
            let ang = rel + k as f32 * 0.07;
            fb.blend_disc(cx + ang.sin() * 60.0 * p as f32, cy - ang.cos() * 60.0 * p as f32, 3.0 * p as f32, 0xFF2020, 0.75 * a);
        }
    }
}

fn draw_status(fb: &mut Framebuffer, game: &Game, pe: Entity, seated_in: Option<Entity>, p: i32) {
    let (w, h) = (fb.w as i32, fb.h as i32);
    let world = &game.world;
    let (Ok(hp), Ok(class), Ok(life), Ok(score), Ok(cd), Ok(ammo), Ok(team), Ok(st)) = (
        world.get::<&Health>(pe),
        world.get::<&Class>(pe),
        world.get::<&Life>(pe),
        world.get::<&Score>(pe),
        world.get::<&Cooldowns>(pe),
        world.get::<&Ammo>(pe),
        world.get::<&Team>(pe),
        world.get::<&Status>(pe),
    ) else {
        return;
    };
    if matches!(*life, Life::Dead { .. }) {
        return;
    }
    let d = def(class.0);
    let wp = &d.weapon;
    let (bw, x0, y0) = (88 * p, w / 2 - 56 * p, h - 31 * p);
    fb.blend_rect(x0 - 4 * p, y0 - 7 * p, bw + 8 * p, 37 * p, 0x000000, 0.5);

    if let Some(ve) = seated_in {
        if let Ok(v) = world.get::<&Vehicle>(ve) {
            fb.text(x0, y0 - 5 * p, &HOVER_TANK.names[v.team as usize].to_uppercase(), p, 0xFFFFFF);
            let frac = (v.hp / v.max_hp).clamp(0.0, 1.0);
            fb.rect(x0, y0 + 2 * p, bw, 4 * p, 0x1A1F26);
            fb.rect(x0, y0 + 2 * p, (bw as f32 * frac) as i32, 4 * p, mix(0xFF3030, 0x40FF60, frac));
            let ready = (1.0 - v.cooldown / HOVER_TANK.weapon.cooldown).clamp(0.0, 1.0);
            fb.rect(x0, y0 + 8 * p, bw, 2 * p, 0x1A1F26);
            fb.rect(x0, y0 + 8 * p, (bw as f32 * ready) as i32, 2 * p, 0xFFB050);
            fb.text(x0, y0 + 11 * p, "E - EXIT", p, 0x9AA3AF);
        }
        return;
    }

    // class, rank, points
    fb.text(x0, y0 - 5 * p, &format!("{} {}", class_name(class.0, team.0).to_uppercase(), rank_name(score.points).to_uppercase()), p, 0xFFFFFF);
    let pts = format!("{} PTS", score.points);
    fb.text(x0 + bw - Framebuffer::text_width(&pts, p), y0 - 5 * p, &pts, p, 0xFFE066);
    // health
    let frac = (hp.cur / hp.max).clamp(0.0, 1.0);
    fb.rect(x0, y0 + 2 * p, bw, 4 * p, 0x1A1F26);
    fb.rect(x0, y0 + 2 * p, (bw as f32 * frac) as i32, 4 * p, mix(0xFF3030, 0x40FF60, frac));
    fb.text(x0 + 2 * p, y0 + 2 * p + p / 2, &format!("{:.0}", hp.cur.max(0.0)), p, 0x000000);

    // cooldown rows: right-click ability, roll, and the Knight's leap
    let bar = |fb: &mut Framebuffer, y: i32, label: String, ready: f32| {
        let ready = ready.clamp(0.0, 1.0);
        fb.rect(x0, y + 3 * p, bw, p, 0x1A1F26);
        fb.rect(x0, y + 3 * p, (bw as f32 * ready) as i32, p, if ready >= 1.0 { 0x40FF60 } else { 0x5A6270 });
        fb.text(x0, y - p, &label, p, if ready >= 1.0 { 0x40FF60 } else { 0x7A8290 });
    };
    let mut y = y0 + 9 * p;
    let ab = if d.ability == Ability::Grenade { format!("RMB GRENADE x{}", ammo.grenades) } else { format!("RMB {}", ability_label(d.ability)) };
    bar(fb, y, ab, if d.ability == Ability::Grenade && ammo.grenades == 0 { 0.0 } else { 1.0 - cd.ability / d.ability_cooldown });
    y += 7 * p;
    if d.ability2 != Ability::None {
        bar(fb, y, format!("G {}", ability_label(d.ability2)), 1.0 - cd.ability2 / d.ability2_cooldown);
        y += 7 * p;
    }
    bar(fb, y, "F ROLL".to_string(), 1.0 - cd.roll / ROLL_COOLDOWN);

    // ammo block
    let ax = x0 + bw + 8 * p;
    fb.blend_rect(ax - 3 * p, y0 - 7 * p, 30 * p, 37 * p, 0x000000, 0.5);
    if wp.melee {
        fb.text(ax, y0 - 5 * p, "SWORD", p, 0x9AD8FF);
        fb.text(ax, y0 + 2 * p, "LMB SWING", p, 0x7A8290);
        if st.swing > 0.0 {
            fb.rect(ax, y0 + 9 * p, 22 * p, p, BLADE_BAR);
        }
    } else {
        let low = ammo.clip as f32 <= wp.clip as f32 * 0.25;
        let clip_col = if ammo.clip == 0 { 0xFF4040 } else if low { 0xFFB050 } else { 0xFFFFFF };
        fb.text(ax, y0 - 5 * p, &format!("{:02}", ammo.clip), p * 2, clip_col);
        fb.text(ax + 13 * p, y0 - 2 * p, &format!("/{}", ammo.reserve), p, 0xAAB2BE);
        if ammo.reload > 0.0 {
            let total = wp.reload * if st.overdrive > 0.0 { 0.5 } else { 1.0 };
            let prog = (1.0 - ammo.reload / total).clamp(0.0, 1.0);
            fb.rect(ax, y0 + 8 * p, 24 * p, 2 * p, 0x1A1F26);
            fb.rect(ax, y0 + 8 * p, (24.0 * p as f32 * prog) as i32, 2 * p, 0xFFB050);
            fb.text(ax, y0 + 12 * p, "RELOADING", p, 0xFFB050);
        } else if ammo.clip < wp.clip && ammo.reserve > 0 {
            fb.text(ax, y0 + 12 * p, "R RELOAD", p, if ammo.clip == 0 { 0xFF4040 } else { 0x7A8290 });
        } else if ammo.clip == 0 {
            fb.text(ax, y0 + 12 * p, "NO AMMO", p, 0xFF4040);
        }
        if d.grenades > 0 {
            fb.text(ax, y0 + 19 * p, &format!("GREN {}", ammo.grenades), p, 0xC8D0C0);
        }
    }
}

const BLADE_BAR: u32 = 0x9AD8FF;

fn draw_death_screen(fb: &mut Framebuffer, game: &Game, pe: Entity, timer: f32, st: &HudState, p: i32) {
    let (w, h) = (fb.w as i32, fb.h as i32);
    fb.blend_rect(0, 0, w, h, 0x300000, 0.45);
    fb.text_center(w / 2, h / 2 - 44 * p, "ELIMINATED", 3 * p, 0xFF5050);
    if let Some(k) = &st.killer {
        fb.text_center(w / 2, h / 2 - 30 * p, &format!("BY {k}"), p, 0xFFFFFF);
    }
    fb.text_center(w / 2, h / 2 - 20 * p, &format!("RESPAWN IN {:.0}", timer.ceil()), 2 * p, 0xFFFFFF);
    let world = &game.world;
    let (Ok(team), Ok(score), Ok(lo)) = (world.get::<&Team>(pe), world.get::<&Score>(pe), world.get::<&Loadout>(pe)) else { return };
    let post = st.spawn_post.filter(|&i| game.posts.get(i).map_or(false, |s| s.owner == Some(team.0)));
    let spawn = post.map_or("AUTOMATIC (FRONT LINE)".to_string(), |i| game.map.posts[i].name.to_uppercase());
    fb.text_center(w / 2, h / 2 - 2 * p, &format!("Z/X SPAWN POINT: {spawn}"), p, 0xDDDDDD);
    let mut y = h / 2 + 9 * p;
    for (i, c) in roster(team.0).iter().enumerate() {
        let d = def(*c);
        let ok = unlocked(*c, score.points, score.force_points);
        let name = class_name(*c, team.0).to_uppercase();
        let label = if ok {
            format!("{} {}", i + 1, name)
        } else if d.force {
            format!("{} {}  LOCKED - FORCE {}/{}", i + 1, name, score.force_points.min(d.unlock), d.unlock)
        } else {
            format!("{} {}  LOCKED - {} PTS", i + 1, name, d.unlock)
        };
        let col = if lo.next == *c { 0xFFE066 } else if ok { 0xBBC2CC } else { 0x5A6270 };
        fb.text_center(w / 2, y, &label, p, col);
        y += 7 * p;
    }
    fb.text_center(w / 2, y + 2 * p, "DYING AS A KNIGHT LOCKS IT AGAIN", p, 0x7A8290);
}

pub fn ability_label(a: Ability) -> &'static str {
    match a {
        Ability::None => "",
        Ability::Mine => "MINE",
        Ability::Dash => "DASH",
        Ability::Shield => "SHIELD",
        Ability::Cloak => "CLOAK",
        Ability::Grenade => "GRENADE",
        Ability::Overdrive => "OVERDRIVE",
        Ability::Sensor => "SENSOR",
        Ability::Rally => "RALLY",
        Ability::ForcePull => "FORCE PULL",
        Ability::ForceLeap => "FORCE LEAP",
    }
}
