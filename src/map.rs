//! Tile map: parsing from the data-driven ASCII format, collision, line-of-sight and
//! Dijkstra flow fields used by bots for navigation.
//!
//! Format (see `assets/maps/`): `;` lines are metadata, everything else is the grid.
//!   `#` tall wall (6 m), `=` mid wall (3 m), `%` low crate (1 m, shoot-over / jump-on), `.` floor, `A`-`Z` command post (floor; position = centroid of that letter).
//!   `; post A owner=0|1|- name=Some Name`
//!   `; terrain: flat|dunes|hills` (default dunes; flat is handy for test arenas).
//!   `; mesa x y radius height` raises a flat-topped plateau (hills terrain), `; pads N` sets vehicle pads per post.

use crate::math::{Vec2, Vec3};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Capture radius of a command post, in tiles (1 tile = 1 metre).
pub const POST_RADIUS: f32 = 5.0;
/// Largest ledge a grounded unit walks up without jumping.
pub const STEP_HEIGHT: f32 = 0.45;

#[derive(Clone, Debug)]
pub struct PostDef {
    pub id: char,
    pub name: String,
    pub pos: Vec2,
    pub initial_owner: Option<u8>,
}

#[derive(Clone, Debug)]
pub struct Map {
    pub name: String,
    pub w: usize,
    pub h: usize,
    solid: Vec<bool>,
    /// Height of each solid tile above the (flattened) ground; 0 for floor.
    top: Vec<f32>,
    /// Ground height at tile corners, (w+1) x (h+1). Flattened near walls and posts.
    terrain: Vec<f32>,
    pub posts: Vec<PostDef>,
    /// Vehicle pads built beside each command post.
    pub pads_per_post: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TerrainStyle {
    Flat,
    Dunes,
    Hills,
}

impl Map {
    pub fn parse(src: &str) -> Result<Map, String> {
        let mut name = String::from("Unnamed");
        let mut style = TerrainStyle::Dunes;
        let mut pads_per_post = 1usize;
        let mut mesas: Vec<(f32, f32, f32, f32)> = Vec::new();
        let mut meta: Vec<(char, Option<u8>, String)> = Vec::new();
        let mut rows: Vec<&str> = Vec::new();
        for line in src.lines() {
            let t = line.trim_end();
            if let Some(m) = t.strip_prefix(';') {
                let m = m.trim();
                if let Some(n) = m.strip_prefix("name:") {
                    name = n.trim().to_string();
                } else if let Some(t) = m.strip_prefix("terrain:") {
                    style = match t.trim() {
                        "flat" => TerrainStyle::Flat,
                        "hills" => TerrainStyle::Hills,
                        _ => TerrainStyle::Dunes,
                    };
                } else if let Some(n) = m.strip_prefix("pads ") {
                    pads_per_post = n.trim().parse().map_err(|_| "bad pads count".to_string())?;
                } else if let Some(rest) = m.strip_prefix("mesa ") {
                    let v: Vec<f32> = rest.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                    if v.len() != 4 {
                        return Err("mesa needs: x y radius height".into());
                    }
                    mesas.push((v[0], v[1], v[2], v[3]));
                } else if let Some(rest) = m.strip_prefix("post ") {
                    let mut it = rest.splitn(3, ' ');
                    let id = it
                        .next()
                        .and_then(|s| s.chars().next())
                        .ok_or("post line needs an id")?;
                    let owner = match it.next().and_then(|s| s.strip_prefix("owner=")) {
                        Some("0") => Some(0),
                        Some("1") => Some(1),
                        _ => None,
                    };
                    let pname = it
                        .next()
                        .and_then(|s| s.strip_prefix("name="))
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    meta.push((id, owner, pname));
                }
            } else if !t.is_empty() {
                rows.push(t);
            }
        }
        let h = rows.len();
        if h == 0 {
            return Err("map has no grid".into());
        }
        let w = rows[0].chars().count();
        let mut solid = vec![false; w * h];
        let mut top = vec![0.0f32; w * h];
        let mut acc: Vec<(char, Vec2, u32)> = Vec::new();
        for (y, row) in rows.iter().enumerate() {
            if row.chars().count() != w {
                return Err(format!("row {y} has width {} (expected {w})", row.chars().count()));
            }
            for (x, c) in row.chars().enumerate() {
                match c {
                    '#' | '=' | '%' => {
                        solid[y * w + x] = true;
                        top[y * w + x] = match c {
                            '#' => 6.0,
                            '=' => 3.0,
                            _ => 1.0,
                        };
                    }
                    '.' => {}
                    'A'..='Z' => {
                        let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                        match acc.iter_mut().find(|(id, _, _)| *id == c) {
                            Some((_, sum, n)) => {
                                *sum += p;
                                *n += 1;
                            }
                            None => acc.push((c, p, 1)),
                        }
                    }
                    other => return Err(format!("unexpected tile {other:?} at ({x},{y})")),
                }
            }
        }
        acc.sort_by_key(|(id, _, _)| *id);
        let posts: Vec<PostDef> = acc
            .into_iter()
            .map(|(id, sum, n)| {
                let m = meta.iter().find(|(mid, _, _)| *mid == id);
                PostDef {
                    id,
                    name: m
                        .map(|(_, _, n)| n.clone())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| format!("Post {id}")),
                    pos: sum * (1.0 / n as f32),
                    initial_owner: m.and_then(|(_, o, _)| *o),
                }
            })
            .collect();
        let terrain = match style {
            TerrainStyle::Flat => vec![0.0; (w + 1) * (h + 1)],
            TerrainStyle::Dunes => build_terrain(w, h, &solid, &posts),
            TerrainStyle::Hills => build_terrain_hills(w, h, &solid, &posts, &mesas),
        };
        // Wall heights are relative to the ground they stand on: make them absolute.
        for ty in 0..h {
            for tx in 0..w {
                if solid[ty * w + tx] {
                    let corners = [(tx, ty), (tx + 1, ty), (tx, ty + 1), (tx + 1, ty + 1)];
                    let base = corners.iter().map(|&(cx, cy)| terrain[cy * (w + 1) + cx]).sum::<f32>() * 0.25;
                    top[ty * w + tx] += base;
                }
            }
        }
        Ok(Map { name, w, h, solid, top, terrain, posts, pads_per_post })
    }

    pub fn is_solid(&self, x: i32, y: i32) -> bool {
        x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 || self.solid[y as usize * self.w + x as usize]
    }
    pub fn solid_at(&self, p: Vec2) -> bool {
        self.is_solid(p.x.floor() as i32, p.y.floor() as i32)
    }

    /// Does a circle of radius `r` at `c` overlap any wall tile?
    pub fn circle_blocked(&self, c: Vec2, r: f32) -> bool {
        for ty in (c.y - r).floor() as i32..=(c.y + r).floor() as i32 {
            for tx in (c.x - r).floor() as i32..=(c.x + r).floor() as i32 {
                if self.is_solid(tx, ty) {
                    let nx = c.x.clamp(tx as f32, tx as f32 + 1.0);
                    let ny = c.y.clamp(ty as f32, ty as f32 + 1.0);
                    let (dx, dy) = (c.x - nx, c.y - ny);
                    if dx * dx + dy * dy < r * r {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Axis-separated move with wall sliding. Deltas must stay well under one tile.
    pub fn move_circle(&self, pos: Vec2, delta: Vec2, r: f32) -> Vec2 {
        let mut p = pos;
        let nx = Vec2::new(p.x + delta.x, p.y);
        if !self.circle_blocked(nx, r) {
            p = nx;
        }
        let ny = Vec2::new(p.x, p.y + delta.y);
        if !self.circle_blocked(ny, r) {
            p = ny;
        }
        p
    }

    /// First wall hit along a->b as a fraction in (0,1], or None if the segment is clear.
    pub fn raycast(&self, a: Vec2, b: Vec2) -> Option<f32> {
        let d = b - a;
        let n = ((d.len() / 0.25).ceil() as i32).max(1);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            if self.solid_at(a + d * t) {
                return Some(t);
            }
        }
        None
    }

    pub fn los(&self, a: Vec2, b: Vec2) -> bool {
        self.raycast(a, b).is_none()
    }

    /// Can a circle of radius `r` walk the straight segment a->b?
    pub fn clear_path(&self, a: Vec2, b: Vec2, r: f32) -> bool {
        let d = b - a;
        let n = ((d.len() / 0.3).ceil() as i32).max(1);
        (0..=n).all(|i| !self.circle_blocked(a + d * (i as f32 / n as f32), r))
    }

    // ------------------------------------------------------------------ 3D queries

    /// Corner height of the terrain mesh at vertex (vx, vy).
    pub fn terrain_vertex(&self, vx: usize, vy: usize) -> f32 {
        self.terrain[vy.min(self.h) * (self.w + 1) + vx.min(self.w)]
    }

    /// Ground height at `p`, using the *same* triangulation the renderer draws
    /// (each tile split along its (0,0)-(1,1) diagonal), so units never float or sink.
    pub fn terrain_at(&self, p: Vec2) -> f32 {
        let x = p.x.clamp(0.0, self.w as f32 - 0.0001);
        let y = p.y.clamp(0.0, self.h as f32 - 0.0001);
        let (tx, ty) = (x.floor() as usize, y.floor() as usize);
        let (fx, fy) = (x - tx as f32, y - ty as f32);
        let v00 = self.terrain_vertex(tx, ty);
        let v10 = self.terrain_vertex(tx + 1, ty);
        let v01 = self.terrain_vertex(tx, ty + 1);
        let v11 = self.terrain_vertex(tx + 1, ty + 1);
        if fx >= fy {
            v00 + fx * (v10 - v00) + fy * (v11 - v10)
        } else {
            v00 + fx * (v11 - v01) + fy * (v01 - v00)
        }
    }

    /// Height of the top of tile (x, y) above sea level: 0 for open floor, infinite off-map.
    pub fn tile_top(&self, x: i32, y: i32) -> f32 {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            f32::INFINITY
        } else {
            self.top[y as usize * self.w + x as usize]
        }
    }

    /// Like `circle_blocked`, but a tile only blocks if its top is above the walker's step reach.
    pub fn circle_blocked_z(&self, c: Vec2, r: f32, feet: f32) -> bool {
        for ty in (c.y - r).floor() as i32..=(c.y + r).floor() as i32 {
            for tx in (c.x - r).floor() as i32..=(c.x + r).floor() as i32 {
                if self.is_solid(tx, ty) && self.tile_top(tx, ty) > feet + STEP_HEIGHT {
                    let nx = c.x.clamp(tx as f32, tx as f32 + 1.0);
                    let ny = c.y.clamp(ty as f32, ty as f32 + 1.0);
                    let (dx, dy) = (c.x - nx, c.y - ny);
                    if dx * dx + dy * dy < r * r {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Axis-separated move with wall sliding that respects heights (crates can be hopped onto).
    pub fn move_circle_z(&self, pos: Vec2, delta: Vec2, r: f32, feet: f32) -> Vec2 {
        let mut p = pos;
        let nx = Vec2::new(p.x + delta.x, p.y);
        if !self.circle_blocked_z(nx, r, feet) {
            p = nx;
        }
        let ny = Vec2::new(p.x, p.y + delta.y);
        if !self.circle_blocked_z(ny, r, feet) {
            p = ny;
        }
        p
    }

    /// Height of the surface a circle at `c` can stand on: terrain, or the top of any crate it
    /// overlaps that is within step reach of `feet`.
    pub fn support_height(&self, c: Vec2, r: f32, feet: f32) -> f32 {
        let mut best = self.terrain_at(c);
        for ty in (c.y - r).floor() as i32..=(c.y + r).floor() as i32 {
            for tx in (c.x - r).floor() as i32..=(c.x + r).floor() as i32 {
                if self.is_solid(tx, ty) {
                    let top = self.tile_top(tx, ty);
                    if top <= feet + STEP_HEIGHT && top > best {
                        let nx = c.x.clamp(tx as f32, tx as f32 + 1.0);
                        let ny = c.y.clamp(ty as f32, ty as f32 + 1.0);
                        let (dx, dy) = (c.x - nx, c.y - ny);
                        if dx * dx + dy * dy < r * r {
                            best = top;
                        }
                    }
                }
            }
        }
        best
    }

    /// First blocked sample along a->b as a fraction in (0,1]: terrain, or a wall/crate whose
    /// top is above the ray. Off-map counts as blocked.
    pub fn ray_hit(&self, a: Vec3, b: Vec3) -> Option<f32> {
        let d = b - a;
        let n = ((d.len() / 0.25).ceil() as i32).max(1);
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let p = a + d * t;
            if p.z < self.terrain_at(p.xy()) {
                return Some(t);
            }
            let (tx, ty) = (p.x.floor() as i32, p.y.floor() as i32);
            if self.is_solid(tx, ty) && p.z < self.tile_top(tx, ty) {
                return Some(t);
            }
        }
        None
    }

    /// The last free point before the first obstacle on a->b (for impacts), if any.
    pub fn ray_hit_point(&self, a: Vec3, b: Vec3) -> Option<Vec3> {
        let n = (((b - a).len() / 0.25).ceil() as i32).max(1);
        self.ray_hit(a, b).map(|t| a + (b - a) * (t - 1.0 / n as f32).max(0.0))
    }

    pub fn los3(&self, a: Vec3, b: Vec3) -> bool {
        self.ray_hit(a, b).is_none()
    }

    /// Is the wall/crate tile at (x,y) solid? (renderer helper)
    pub fn solid_tiles(&self) -> impl Iterator<Item = (usize, usize, f32)> + '_ {
        (0..self.h).flat_map(move |y| (0..self.w).filter(move |&x| self.solid[y * self.w + x]).map(move |x| (x, y, self.top[y * self.w + x])))
    }

    fn near_wall(&self, x: i32, y: i32) -> bool {
        (-1..=1).any(|j| (-1..=1).any(|i| self.is_solid(x + i, y + j)))
    }

    /// Distance-to-goal field over walkable tiles (8-connected, no corner cutting,
    /// mild penalty for hugging walls so bots keep clear of corners).
    pub fn flow_field(&self, goal: Vec2) -> FlowField {
        self.flow_field_margin(goal, 0)
    }

    /// Flow field that keeps `margin` tiles clear of every wall (for wide vehicles).
    pub fn flow_field_margin(&self, goal: Vec2, margin: i32) -> FlowField {
        let clear = |x: i32, y: i32| !self.is_solid(x, y) && (margin == 0 || !(-margin..=margin).any(|j| (-margin..=margin).any(|i| self.is_solid(x + i, y + j))));
        let mut dist = vec![f32::INFINITY; self.w * self.h];
        // ground height at every tile centre, so steep climbs cost extra
        let hc: Vec<f32> = (0..self.w * self.h).map(|i| self.terrain_at(Vec2::new((i % self.w) as f32 + 0.5, (i / self.w) as f32 + 0.5))).collect();
        let (gx, gy) = (goal.x.floor() as i32, goal.y.floor() as i32);
        let mut heap = BinaryHeap::new();
        if clear(gx, gy) {
            dist[gy as usize * self.w + gx as usize] = 0.0;
            heap.push(Reverse((0u32, gx, gy)));
        }
        while let Some(Reverse((c, x, y))) = heap.pop() {
            let cur = dist[y as usize * self.w + x as usize];
            if c as f32 / 100.0 > cur + 1e-3 {
                continue;
            }
            for (dx, dy) in NEIGHBOURS {
                let (nx, ny) = (x + dx, y + dy);
                if !clear(nx, ny) || (dx != 0 && dy != 0 && (!clear(x + dx, y) || !clear(x, y + dy))) {
                    continue;
                }
                let step = if dx != 0 && dy != 0 { 1.414 } else { 1.0 };
                let idx = ny as usize * self.w + nx as usize;
                let slope = (hc[idx] - hc[y as usize * self.w + x as usize]).abs();
                let nd = cur + step + if self.near_wall(nx, ny) { 0.5 } else { 0.0 } + 2.5 * slope;
                if nd < dist[idx] {
                    dist[idx] = nd;
                    heap.push(Reverse(((nd * 100.0) as u32, nx, ny)));
                }
            }
        }
        FlowField { w: self.w, h: self.h, dist }
    }
}

// ---------------------------------------------------------------------- terrain

fn hash2(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x27d4_eb2d) ^ (y as u32).wrapping_mul(0x1656_67b1);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h & 0xFF_FFFF) as f32 / 16_777_216.0
}

fn value_noise(x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (x - xi, y - yi);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (xi, yi) = (xi as i32, yi as i32);
    let top = hash2(xi, yi) + (hash2(xi + 1, yi) - hash2(xi, yi)) * sx;
    let bot = hash2(xi, yi + 1) + (hash2(xi + 1, yi + 1) - hash2(xi, yi + 1)) * sx;
    top + (bot - top) * sy
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Deterministic rolling dunes, flattened to exactly 0 next to walls (so wall bases are flush)
/// and around command posts (so structures sit level).
fn build_terrain(w: usize, h: usize, solid: &[bool], posts: &[PostDef]) -> Vec<f32> {
    let mut out = vec![0.0; (w + 1) * (h + 1)];
    for vy in 0..=h {
        for vx in 0..=w {
            let (x, y) = (vx as f32, vy as f32);
            // distance from this corner to the nearest solid tile (searched within 3 tiles)
            let mut d_solid: f32 = 3.0;
            for ty in vy.saturating_sub(3)..(vy + 3).min(h) {
                for tx in vx.saturating_sub(3)..(vx + 3).min(w) {
                    if solid[ty * w + tx] {
                        let nx = x.clamp(tx as f32, tx as f32 + 1.0);
                        let ny = y.clamp(ty as f32, ty as f32 + 1.0);
                        d_solid = d_solid.min(((x - nx).powi(2) + (y - ny).powi(2)).sqrt());
                    }
                }
            }
            let d_post = posts.iter().map(|p| (Vec2::new(x, y) - p.pos).len()).fold(f32::INFINITY, f32::min);
            let flat = smoothstep(0.0, 3.0, d_solid).min(smoothstep(POST_RADIUS + 1.0, POST_RADIUS + 5.0, d_post));
            // Noise is averaged with its point-mirror (x,y) -> (w-x,h-y) so the dunes are as
            // symmetric as the layout: neither base gets a high-ground advantage.
            let noise = |x: f32, y: f32| (value_noise(x / 14.0, y / 14.0) - 0.5) * 2.8 + (value_noise(x / 6.0 + 40.0, y / 6.0) - 0.5) * 0.7;
            let n = (noise(x, y) + noise(w as f32 - x, h as f32 - y)) * std::f32::consts::FRAC_1_SQRT_2;
            out[vy * (w + 1) + vx] = n * flat;
        }
    }
    out
}

/// Big rolling hills (point-symmetric), flat valleys around command posts, flat-topped mesas
/// you can climb for sniping, and wall footprints levelled so buildings sit flush on slopes.
fn build_terrain_hills(w: usize, h: usize, solid: &[bool], posts: &[PostDef], mesas: &[(f32, f32, f32, f32)]) -> Vec<f32> {
    let (wf, hf) = (w as f32, h as f32);
    let noise = |x: f32, y: f32| (value_noise(x / 46.0, y / 46.0) - 0.5) * 2.0 + (value_noise(x / 19.0 + 11.0, y / 19.0) - 0.5) * 0.7 + (value_noise(x / 7.0 + 5.0, y / 7.0 + 3.0) - 0.5) * 0.16;
    let stride = w + 1;
    let mut raw = vec![0.0f32; stride * (h + 1)];
    for vy in 0..=h {
        for vx in 0..=w {
            let (x, y) = (vx as f32, vy as f32);
            let n = (noise(x, y) + noise(wf - x, hf - y)) * std::f32::consts::FRAC_1_SQRT_2;
            let d_post = posts.iter().map(|p| (Vec2::new(x, y) - p.pos).len()).fold(f32::INFINITY, f32::min);
            let mut hgt = n * 5.0 * smoothstep(POST_RADIUS + 1.0, POST_RADIUS + 10.0, d_post);
            for &(mx, my, mr, mh) in mesas {
                let wgt = smoothstep(mr, mr - 7.0, (Vec2::new(x, y) - Vec2::new(mx, my)).len());
                hgt = hgt * (1.0 - wgt) + mh * wgt;
            }
            raw[vy * stride + vx] = hgt;
        }
    }
    // level each wall footprint: its corner vertices take the mean ground height under the wall
    let mut sum = vec![0.0f32; raw.len()];
    let mut cnt = vec![0u32; raw.len()];
    for ty in 0..h {
        for tx in 0..w {
            if solid[ty * w + tx] {
                let corners = [(tx, ty), (tx + 1, ty), (tx, ty + 1), (tx + 1, ty + 1)];
                let base = corners.iter().map(|&(cx, cy)| raw[cy * stride + cx]).sum::<f32>() * 0.25;
                for &(cx, cy) in &corners {
                    sum[cy * stride + cx] += base;
                    cnt[cy * stride + cx] += 1;
                }
            }
        }
    }
    let over: Vec<Option<f32>> = (0..raw.len()).map(|i| (cnt[i] > 0).then(|| sum[i] / cnt[i] as f32)).collect();
    let mut out = raw.clone();
    for vy in 0..=h {
        for vx in 0..=w {
            let i = vy * stride + vx;
            if let Some(o) = over[i] {
                out[i] = o;
                continue;
            }
            // blend toward the nearest levelled vertex within 3 tiles
            let mut best: Option<(f32, f32)> = None;
            for ny in vy.saturating_sub(3)..=(vy + 3).min(h) {
                for nx in vx.saturating_sub(3)..=(vx + 3).min(w) {
                    if let Some(o) = over[ny * stride + nx] {
                        let d = (((nx as f32 - vx as f32).powi(2) + (ny as f32 - vy as f32).powi(2))).sqrt();
                        if d <= 3.0 && best.map_or(true, |(bd, _)| d < bd) {
                            best = Some((d, o));
                        }
                    }
                }
            }
            if let Some((d, o)) = best {
                let wgt = 1.0 - smoothstep(0.0, 3.0, d);
                out[i] = raw[i] + (o - raw[i]) * wgt;
            }
        }
    }
    out
}

const NEIGHBOURS: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)];

#[derive(Clone, Debug)]
pub struct FlowField {
    w: usize,
    h: usize,
    dist: Vec<f32>,
}

impl FlowField {
    pub fn dist_at(&self, p: Vec2) -> f32 {
        let (x, y) = (p.x.floor() as i32, p.y.floor() as i32);
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return f32::INFINITY;
        }
        self.dist[y as usize * self.w + x as usize]
    }

    /// Unit vector towards the best neighbouring tile centre (zero at the goal / unreachable).
    pub fn next_dir(&self, map: &Map, p: Vec2) -> Vec2 {
        let (cx, cy) = (p.x.floor() as i32, p.y.floor() as i32);
        let mut best = self.dist_at(p);
        if !best.is_finite() {
            return Vec2::ZERO;
        }
        let mut target = None;
        for (dx, dy) in NEIGHBOURS {
            if map.is_solid(cx + dx, cy + dy) || (dx != 0 && dy != 0 && (map.is_solid(cx + dx, cy) || map.is_solid(cx, cy + dy))) {
                continue;
            }
            let d = self.dist[(cy + dy) as usize * self.w + (cx + dx) as usize];
            if d < best {
                best = d;
                target = Some(Vec2::new((cx + dx) as f32 + 0.5, (cy + dy) as f32 + 0.5));
            }
        }
        target.map_or(Vec2::ZERO, |t| (t - p).norm())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY: &str = "; name: Tiny\n; post A owner=0 name=Alpha\n; post B owner=- name=Beta\n\
#########\n#A.....B#\n#.#####.#\n#.......#\n#########\n";

    #[test]
    fn parses_posts_and_meta() {
        let m = Map::parse(TINY).unwrap();
        assert_eq!((m.w, m.h), (9, 5));
        assert_eq!(m.posts.len(), 2);
        assert_eq!(m.posts[0].name, "Alpha");
        assert_eq!(m.posts[0].initial_owner, Some(0));
        assert_eq!(m.posts[1].initial_owner, None);
    }

    #[test]
    fn rejects_ragged_rows() {
        assert!(Map::parse("###\n##\n").is_err());
    }

    #[test]
    fn walls_block_los_and_movement() {
        let m = Map::parse(TINY).unwrap();
        assert!(m.los(Vec2::new(1.5, 1.5), Vec2::new(7.5, 1.5)));
        assert!(!m.los(Vec2::new(1.5, 1.5), Vec2::new(4.5, 3.5)));
        let p = m.move_circle(Vec2::new(1.5, 1.5), Vec2::new(0.0, -2.0), 0.4);
        assert!(p.y >= 1.4, "must not enter the border wall: {p:?}");
    }

    #[test]
    fn flow_field_routes_around_walls() {
        let m = Map::parse(TINY).unwrap();
        let f = m.flow_field(m.posts[1].pos);
        assert!(f.dist_at(m.posts[0].pos).is_finite());
        // From the bottom-left, the field must not point straight into the inner wall.
        let d = f.next_dir(&m, Vec2::new(1.5, 3.5));
        assert!(d.len() > 0.5);
    }

    #[test]
    fn terrain_is_flat_at_walls_and_posts_and_hilly_elsewhere() {
        let m = Map::parse(include_str!("../assets/maps/dune_crossing.txt")).unwrap();
        for p in &m.posts {
            assert!(m.terrain_at(p.pos).abs() < 1e-4, "post {} not level", p.id);
        }
        for (x, y, _) in m.solid_tiles() {
            assert!(m.terrain_vertex(x, y).abs() < 1e-4, "wall base not flush at ({x},{y})");
        }
        let (mut lo, mut hi) = (0.0f32, 0.0f32);
        for vy in 0..=m.h {
            for vx in 0..=m.w {
                lo = lo.min(m.terrain_vertex(vx, vy));
                hi = hi.max(m.terrain_vertex(vx, vy));
            }
        }
        assert!(hi - lo > 1.0 && hi - lo < 4.5, "terrain relief {:.2}", hi - lo);
    }

    fn basin() -> Map {
        Map::parse(include_str!("../assets/maps/grand_basin.txt")).unwrap()
    }

    #[test]
    fn the_big_map_parses_with_nine_connected_posts_and_pads() {
        let m = basin();
        assert_eq!((m.w, m.h, m.posts.len(), m.pads_per_post), (241, 161, 9, 2));
        let f = m.flow_field(m.posts[0].pos);
        for p in &m.posts {
            assert!(f.dist_at(p.pos).is_finite(), "post {} unreachable", p.id);
        }
        let wide = m.flow_field_margin(m.posts[0].pos, 1);
        for p in &m.posts {
            assert!(wide.dist_at(p.pos).is_finite(), "post {} unreachable for tanks", p.id);
        }
        assert_eq!(m.posts.iter().filter(|p| p.initial_owner == Some(0)).count(), 3);
        assert_eq!(m.posts.iter().filter(|p| p.initial_owner == Some(1)).count(), 3);
    }

    #[test]
    fn the_big_map_has_real_hills_and_climbable_vantage_points() {
        let m = basin();
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for vy in 0..=m.h {
            for vx in 0..=m.w {
                let t = m.terrain_vertex(vx, vy);
                lo = lo.min(t);
                hi = hi.max(t);
            }
        }
        assert!(hi - lo > 9.0, "relief only {:.1} m", hi - lo);
        // each mesa top is a flat plateau well above the posts, and posts stay level
        for (x, y, top) in [(40.0f32, 80.0f32, 7.0f32), (82.0, 36.0, 8.0), (84.0, 126.0, 6.0), (201.0, 81.0, 7.0)] {
            let t = m.terrain_at(Vec2::new(x + 0.3, y + 0.3));
            assert!((t - top).abs() < 0.2, "mesa at ({x},{y}) is {t:.2} m, want {top}");
        }
        for p in &m.posts {
            assert!(m.terrain_at(p.pos).abs() < 0.3, "post {} sits at {:.2} m", p.id, m.terrain_at(p.pos));
        }
    }

    #[test]
    fn the_big_map_is_point_symmetric_including_the_hills() {
        let m = basin();
        for &(x, y) in &[(20usize, 17usize), (90, 60), (130, 44), (61, 120), (45, 90)] {
            let (a, b) = (m.terrain_vertex(x, y), m.terrain_vertex(m.w - x, m.h - y));
            assert!((a - b).abs() < 1e-3, "({x},{y}): {a} vs {b}");
        }
    }

    #[test]
    fn walls_on_slopes_sit_flush_and_stand_their_nominal_height_above_the_ground() {
        let m = basin();
        let mut checked = 0;
        for (x, y, top) in m.solid_tiles().step_by(37) {
            let corners = [m.terrain_vertex(x, y), m.terrain_vertex(x + 1, y), m.terrain_vertex(x, y + 1), m.terrain_vertex(x + 1, y + 1)];
            let (lo, hi) = (corners.iter().cloned().fold(f32::MAX, f32::min), corners.iter().cloned().fold(f32::MIN, f32::max));
            assert!(hi - lo < 1.6, "wall footprint at ({x},{y}) tilted {:.2} m", hi - lo);
            let mean = corners.iter().sum::<f32>() / 4.0;
            let rel = top - mean;
            assert!([1.0f32, 3.0, 6.0].iter().any(|h| (rel - h).abs() < 0.01), "top {top} over ground {mean}");
            checked += 1;
        }
        assert!(checked > 100);
    }

    #[test]
    fn flow_fields_route_around_a_steep_mesa_instead_of_over_it() {
        // an open room with an 8 m mesa dead centre between the two posts
        let mut src = String::from("; name: T\n; terrain: hills\n; mesa 30 15 9 8.0\n; post A owner=0 name=A\n; post B owner=1 name=B\n");
        src.push_str(&"#".repeat(61));
        src.push('\n');
        for y in 0..29 {
            let mut row = ".".repeat(59);
            if y == 14 {
                row.replace_range(4..5, "A");
                row.replace_range(54..55, "B");
            }
            src.push_str(&format!("#{row}#\n"));
        }
        src.push_str(&"#".repeat(61));
        src.push('\n');
        let m = Map::parse(&src).unwrap();
        assert!(m.terrain_at(Vec2::new(30.0, 15.0)) > 7.5, "the mesa is there");
        let f = m.flow_field(m.posts[1].pos);
        let (mut p, mut peak) = (m.posts[0].pos, 0.0f32);
        for _ in 0..400 {
            let d = f.next_dir(&m, p);
            if d.len_sq() == 0.0 {
                break;
            }
            p = p + d * 0.5;
            peak = peak.max(m.terrain_at(p));
        }
        assert!(p.dist(m.posts[1].pos) < 3.0, "path should reach the far post, ended at {p:?}");
        assert!(peak < 5.0, "bots should skirt the mesa, but the path climbed to {peak:.1} m");
    }

    #[test]
    fn terrain_is_point_symmetric_like_the_layout() {
        let m = Map::parse(include_str!("../assets/maps/dune_crossing.txt")).unwrap();
        for &(x, y) in &[(10usize, 7usize), (31, 44), (60, 20), (47, 33)] {
            let (a, b) = (m.terrain_vertex(x, y), m.terrain_vertex(m.w - x, m.h - y));
            assert!((a - b).abs() < 1e-4, "({x},{y}): {a} vs {b}");
        }
    }

    #[test]
    fn terrain_at_matches_vertices_and_interpolates_continuously() {
        let m = Map::parse(include_str!("../assets/maps/dune_crossing.txt")).unwrap();
        for &(x, y) in &[(20usize, 20usize), (33, 41), (60, 9)] {
            assert!((m.terrain_at(Vec2::new(x as f32, y as f32)) - m.terrain_vertex(x, y)).abs() < 1e-3);
        }
        let a = m.terrain_at(Vec2::new(33.49, 41.2));
        let b = m.terrain_at(Vec2::new(33.51, 41.2));
        assert!((a - b).abs() < 0.1, "discontinuity across a tile diagonal: {a} vs {b}");
    }

    #[test]
    fn crates_are_hoppable_but_tall_walls_are_not() {
        let src = "#######\n#A.%.=#\n#.....#\n#######\n";
        let m = Map::parse(src).unwrap();
        let at_crate = Vec2::new(3.5, 1.5);
        assert!(m.circle_blocked_z(at_crate, 0.4, 0.0), "can't walk through a crate from the ground");
        assert!(!m.circle_blocked_z(at_crate, 0.4, 0.7), "can step onto a 1 m crate from 0.7 m up");
        assert!((m.support_height(at_crate, 0.4, 0.7) - 1.0).abs() < 1e-5);
        assert!(m.circle_blocked_z(Vec2::new(5.5, 1.5), 0.4, 1.9), "3 m wall still blocks at 1.9 m");
    }

    #[test]
    fn rays_pass_over_crates_but_not_walls() {
        let src = "#########\n#A..%...#\n#.......#\n#########\n";
        let m = Map::parse(src).unwrap();
        let low = |z: f32| Vec3::new(1.5, 1.5, z);
        let far = |z: f32| Vec3::new(7.5, 1.5, z);
        assert!(m.ray_hit(low(0.5), far(0.5)).is_some(), "crate blocks a low shot");
        assert!(m.ray_hit(low(1.6), far(1.6)).is_none(), "a high shot clears the crate");
        let (end, p) = (Vec3::new(8.5, 1.5, 0.5), m.ray_hit_point(low(0.5), Vec3::new(8.5, 1.5, 0.5)));
        assert!(p.unwrap().x < end.x);
    }

    #[test]
    fn default_map_is_fully_connected() {
        let m = Map::parse(include_str!("../assets/maps/dune_crossing.txt")).unwrap();
        assert_eq!(m.posts.len(), 5);
        let f = m.flow_field(m.posts[0].pos);
        for p in &m.posts {
            assert!(f.dist_at(p.pos).is_finite(), "post {} unreachable", p.id);
        }
    }
}
