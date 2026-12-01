//! Turns the ECS world into 3D geometry and draws it with `gfx`.
//!
//! Static geometry (terrain, buildings, crates, post platforms, mountains) is built once per map
//! into spatial chunks that are frustum- and distance-culled every frame; units, vehicles, packs,
//! grenades, bolts and effects are rebuilt each frame (units with level-of-detail). All art is
//! primitive low-poly shapes - no external assets.

use hecs::Entity;

use crate::classes::*;
use crate::components::*;
use crate::game::*;
use crate::gfx::*;
use crate::map::{Map, POST_RADIUS};
use crate::math::{Vec2, Vec3};

pub const TEAM_ARMOR: [Rgb; 2] = [[0.86, 0.88, 0.93], [0.34, 0.35, 0.40]];
pub const TEAM_DARK: [Rgb; 2] = [[0.30, 0.33, 0.40], [0.12, 0.12, 0.14]];
pub const TEAM_ACCENT: [Rgb; 2] = [[0.15, 0.45, 0.95], [1.0, 0.50, 0.12]];
pub const TEAM_BOLT: [u32; 2] = [0x8CCBFF, 0xFF8C59];
/// Laser-sword colours (Lumen Knight / Umbral Reaver).
pub const BLADE: [u32; 2] = [0x7FD8FF, 0xFF4545];
const NEUTRAL: u32 = 0xA0A8B4;
const CHUNK: f32 = 16.0;
const FAR_CULL: f32 = 380.0;

fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 16;
    (h & 0xFFFF) as f32 / 65536.0
}

fn scale(c: Rgb, k: f32) -> Rgb {
    [c[0] * k, c[1] * k, c[2] * k]
}

fn lerp3(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ---------------------------------------------------------------------- static world

struct Chunk {
    centre: Vec3,
    radius: f32,
    tris: Vec<Tri>,
}

pub struct SceneCache {
    chunks: Vec<Chunk>,
    /// Always drawn: the endless desert floor and the mountain skyline.
    far: Vec<Tri>,
}

impl SceneCache {
    pub fn new(map: &Map, pads: &[Pad]) -> SceneCache {
        let mut m = Mesh::default();
        build_terrain(&mut m, map, pads);
        build_walls(&mut m, map);
        build_posts(&mut m, map, pads);
        let mut far = Mesh::default();
        build_skirt(&mut far, map);
        build_mountains(&mut far, map);

        // bucket the static triangles into 16x16-tile chunks
        let (cw, ch) = ((map.w as f32 / CHUNK).ceil() as usize + 1, (map.h as f32 / CHUNK).ceil() as usize + 1);
        let mut buckets: Vec<Vec<Tri>> = vec![Vec::new(); cw * ch];
        for t in m.tris {
            let c = (t.p[0] + t.p[1] + t.p[2]) * (1.0 / 3.0);
            let (cx, cy) = (((c.x / CHUNK).max(0.0) as usize).min(cw - 1), ((c.y / CHUNK).max(0.0) as usize).min(ch - 1));
            buckets[cy * cw + cx].push(t);
        }
        let chunks = buckets
            .into_iter()
            .filter(|b| !b.is_empty())
            .map(|tris| {
                let (mut lo, mut hi) = (Vec3::new(f32::MAX, f32::MAX, f32::MAX), Vec3::new(f32::MIN, f32::MIN, f32::MIN));
                for t in &tris {
                    for p in &t.p {
                        lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                        hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
                    }
                }
                let centre = (lo + hi) * 0.5;
                Chunk { centre, radius: (hi - lo).len() * 0.5 + 0.5, tris }
            })
            .collect();
        SceneCache { chunks, far: far.tris }
    }

    /// Total static triangles (all chunks plus the always-drawn skirt and mountains).
    pub fn tri_count(&self) -> usize {
        self.chunks.iter().map(|c| c.tris.len()).sum::<usize>() + self.far.len()
    }

    /// How many chunks / triangles the camera would actually draw.
    pub fn visible(&self, cam: &Camera) -> (usize, usize) {
        let v: Vec<&Chunk> = self.chunks.iter().filter(|c| sphere_visible(cam, c.centre, c.radius, FAR_CULL)).collect();
        (v.len(), v.iter().map(|c| c.tris.len()).sum())
    }
}

/// Is a bounding sphere inside the view frustum (and within `far`)?
pub fn sphere_visible(cam: &Camera, centre: Vec3, r: f32, far: f32) -> bool {
    let v = cam.to_cam(centre);
    if v.z + r < cam.near || v.z - r > far {
        return false;
    }
    let (fx, fy) = (cam.cx / cam.focal, cam.cy / cam.focal);
    let (nx, ny) = ((1.0 + fx * fx).sqrt(), (1.0 + fy * fy).sqrt());
    !((v.x - fx * v.z) / nx > r || (-v.x - fx * v.z) / nx > r || (v.y - fy * v.z) / ny > r || (-v.y - fy * v.z) / ny > r)
}

fn build_terrain(m: &mut Mesh, map: &Map, pads: &[Pad]) {
    let sand_a = [0.74, 0.64, 0.48];
    let rock = [0.50, 0.43, 0.36];
    let plateau = [0.66, 0.60, 0.50];
    let scrub = [0.55, 0.56, 0.38];
    for ty in 0..map.h {
        for tx in 0..map.w {
            if map.is_solid(tx as i32, ty as i32) {
                continue;
            }
            let v = |dx: usize, dy: usize| Vec3::new((tx + dx) as f32, (ty + dy) as f32, map.terrain_vertex(tx + dx, ty + dy));
            let (v00, v10, v01, v11) = (v(0, 0), v(1, 0), v(0, 1), v(1, 1));
            let centre = Vec2::new(tx as f32 + 0.5, ty as f32 + 0.5);
            let avg_h = (v00.z + v10.z + v01.z + v11.z) * 0.25;
            let n = hash(tx as i32, ty as i32);
            let na = (v10 - v00).cross(v11 - v00).norm();
            let nb = (v11 - v00).cross(v01 - v00).norm();
            let slope = 1.0 - (na.z + nb.z) * 0.5;
            // sand in the valleys, scrubby low ground, bare rock on slopes, pale gravel on mesa tops
            let mut col = lerp3(sand_a, scrub, smooth(-0.5, -3.0, avg_h) * 0.8);
            col = lerp3(col, rock, smooth(0.10, 0.34, slope));
            if avg_h > 4.0 && slope < 0.12 {
                col = lerp3(col, plateau, 0.85);
            }
            col = scale([col[0] + 0.04 * (n - 0.5), col[1] + 0.04 * (n - 0.5), col[2] + 0.03 * (n - 0.5)], 0.94 + 0.012 * avg_h.clamp(-4.0, 9.0));
            if map.posts.iter().any(|p| p.pos.dist(centre) < POST_RADIUS - 0.7) {
                col = scale([0.50, 0.50, 0.53], 0.95 + 0.08 * n);
            }
            if pads.iter().any(|p| (p.pos.x - centre.x).abs() < 2.5 && (p.pos.y - centre.y).abs() < 2.5) {
                col = scale([0.30, 0.31, 0.34], 0.95 + 0.08 * n);
            }
            m.tri(v00, v10, v11, na, col);
            m.tri(v00, v11, v01, nb, col);
        }
    }
}

/// An endless desert floor around the arena (only seen from above the walls).
fn build_skirt(m: &mut Mesh, map: &Map) {
    let far = 600.0;
    let (w, h) = (map.w as f32, map.h as f32);
    let up = Vec3::new(0.0, 0.0, 1.0);
    let c = [0.70, 0.58, 0.40];
    let z = -0.5;
    let q = |m: &mut Mesh, x0: f32, y0: f32, x1: f32, y1: f32| m.quad(Vec3::new(x0, y0, z), Vec3::new(x1, y0, z), Vec3::new(x1, y1, z), Vec3::new(x0, y1, z), up, c);
    q(m, -far, -far, w + far, 0.0);
    q(m, -far, h, w + far, h + far);
    q(m, -far, 0.0, 0.0, h);
    q(m, w, 0.0, w + far, h);
}

fn build_walls(m: &mut Mesh, map: &Map) {
    let (xp, xm, yp, ym) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, -1.0, 0.0));
    for (tx, ty, top) in map.solid_tiles() {
        let (x, y) = (tx as f32, ty as f32);
        let n = hash(tx as i32, ty as i32);
        let base_h = (map.terrain_vertex(tx, ty) + map.terrain_vertex(tx + 1, ty) + map.terrain_vertex(tx, ty + 1) + map.terrain_vertex(tx + 1, ty + 1)) * 0.25;
        let rel = top - base_h;
        let (base, cap): (Rgb, Rgb) = if rel >= 5.0 {
            ([0.58, 0.55, 0.50], [0.66, 0.63, 0.58])
        } else if rel >= 2.0 {
            ([0.66, 0.58, 0.44], [0.74, 0.66, 0.50])
        } else {
            ([0.30, 0.40, 0.52], [0.85, 0.48, 0.18])
        };
        let (base, cap) = (scale(base, 0.95 + 0.1 * n), scale(cap, 0.95 + 0.1 * n));
        m.quad(Vec3::new(x, y, top), Vec3::new(x + 1.0, y, top), Vec3::new(x + 1.0, y + 1.0, top), Vec3::new(x, y + 1.0, top), Vec3::new(0.0, 0.0, 1.0), cap);
        for (dx, dy, nrm) in [(1i32, 0i32, xp), (-1, 0, xm), (0, 1, yp), (0, -1, ym)] {
            let (nx, ny) = (tx as i32 + dx, ty as i32 + dy);
            if nx < 0 || ny < 0 || nx >= map.w as i32 || ny >= map.h as i32 {
                continue; // outer face of the border wall: never seen
            }
            let neighbour_solid = map.is_solid(nx, ny);
            let ntop = if neighbour_solid { map.tile_top(nx, ny) } else { f32::NEG_INFINITY };
            if neighbour_solid && ntop >= top {
                continue;
            }
            let ((ax, ay), (bx, by)) = match (dx, dy) {
                (1, 0) => ((tx + 1, ty), (tx + 1, ty + 1)),
                (-1, 0) => ((tx, ty), (tx, ty + 1)),
                (0, 1) => ((tx, ty + 1), (tx + 1, ty + 1)),
                _ => ((tx, ty), (tx + 1, ty)),
            };
            // the bottom edge follows the ground (or the lower neighbouring wall)
            let (za, zb) = if neighbour_solid { (ntop - 0.2, ntop - 0.2) } else { (map.terrain_vertex(ax, ay) - 0.4, map.terrain_vertex(bx, by) - 0.4) };
            let (pa, pb) = ((ax as f32, ay as f32), (bx as f32, by as f32));
            let zmid = (za + zb) * 0.5;
            let split_a = (za + 1.2).min(top);
            let split_b = (zb + 1.2).min(top);
            let tall = top - zmid > 2.2;
            let (la, lb) = if tall { (split_a, split_b) } else { (top, top) };
            let darker = scale(base, 0.78);
            m.quad(Vec3::new(pa.0, pa.1, za), Vec3::new(pb.0, pb.1, zb), Vec3::new(pb.0, pb.1, lb), Vec3::new(pa.0, pa.1, la), nrm, darker);
            if tall {
                m.quad(Vec3::new(pa.0, pa.1, la), Vec3::new(pb.0, pb.1, lb), Vec3::new(pb.0, pb.1, top), Vec3::new(pa.0, pa.1, top), nrm, base);
                m.quad(Vec3::new(pa.0, pa.1, top - 0.35), Vec3::new(pb.0, pb.1, top - 0.35), Vec3::new(pb.0, pb.1, top - 0.2), Vec3::new(pa.0, pa.1, top - 0.2), nrm, scale(cap, 0.9));
            }
        }
    }
}

fn build_posts(m: &mut Mesh, map: &Map, pads: &[Pad]) {
    let id = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
    let (c45, s45) = (std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2);
    let rot45 = [Vec3::new(c45, s45, 0.0), Vec3::new(-s45, c45, 0.0), Vec3::new(0.0, 0.0, 1.0)];
    for p in &map.posts {
        let z = map.terrain_at(p.pos);
        let c = Vec3::from_xy(p.pos, z);
        m.obox(c + Vec3::new(0.0, 0.0, 0.12), id, [2.3, 2.3, 0.12], [0.58, 0.59, 0.63]);
        m.obox(c + Vec3::new(0.0, 0.0, 0.12), rot45, [2.3, 2.3, 0.11], [0.54, 0.55, 0.59]);
        m.obox(c + Vec3::new(0.0, 0.0, 2.1), id, [0.5, 0.5, 1.85], [0.40, 0.42, 0.47]);
        m.obox(c + Vec3::new(0.0, 0.0, 1.0), rot45, [0.62, 0.62, 0.12], [0.28, 0.30, 0.34]);
        m.obox(c + Vec3::new(0.0, 0.0, 3.2), rot45, [0.62, 0.62, 0.12], [0.28, 0.30, 0.34]);
        m.obox(c + Vec3::new(0.0, 0.0, 4.1), id, [0.7, 0.7, 0.12], [0.30, 0.32, 0.36]);
        for (dx, dy) in [(1.9, 1.9), (-1.9, 1.9), (1.9, -1.9), (-1.9, -1.9)] {
            m.obox(c + Vec3::new(dx, dy, 0.55), id, [0.22, 0.22, 0.35], [0.26, 0.28, 0.32]);
        }
    }
    for pad in pads {
        let c = Vec3::from_xy(pad.pos, map.terrain_at(pad.pos));
        m.obox(c + Vec3::new(0.0, 0.0, 0.05), id, [2.4, 2.4, 0.05], [0.20, 0.21, 0.24]);
        for (dx, dy) in [(2.1, 2.1), (-2.1, 2.1), (2.1, -2.1), (-2.1, -2.1)] {
            m.obox(c + Vec3::new(dx, dy, 0.11), id, [0.3, 0.3, 0.02], [0.9, 0.75, 0.12]);
        }
    }
}

/// A ring of far-off peaks for the skyline.
fn build_mountains(m: &mut Mesh, map: &Map) {
    let centre = Vec2::new(map.w as f32, map.h as f32) * 0.5;
    let reach = (map.w.max(map.h) as f32) * 0.5;
    let n = 26;
    for i in 0..n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        let jitter = hash(i, 77);
        let r = reach * 1.25 + 120.0 + jitter * 90.0;
        let base = Vec3::new(centre.x + a.cos() * r * 1.35, centre.y + a.sin() * r, -2.0);
        let (height, radius) = (30.0 + hash(i, 9) * 44.0, 46.0 + hash(i, 5) * 30.0);
        let apex = base + Vec3::new(0.0, 0.0, height);
        let sides = 6;
        let col = [0.50 - 0.1 * jitter, 0.40 - 0.08 * jitter, 0.33 - 0.06 * jitter];
        for k in 0..sides {
            let (a0, a1) = (k as f32 / sides as f32 * std::f32::consts::TAU, (k + 1) as f32 / sides as f32 * std::f32::consts::TAU);
            let p0 = base + Vec3::new(a0.cos() * radius, a0.sin() * radius, 0.0);
            let p1 = base + Vec3::new(a1.cos() * radius, a1.sin() * radius, 0.0);
            let mut nrm = (p1 - p0).cross(apex - p0).norm();
            if nrm.dot(p0 - base) < 0.0 {
                nrm = -nrm;
            }
            m.tri(p0, p1, apex, nrm, col);
        }
    }
}

// ---------------------------------------------------------------------- dynamic models

struct ClassLook {
    gun_len: f32,
    gun_th: f32,
    gun_col: Rgb,
}

fn look(class: ClassId) -> ClassLook {
    let (gun_len, gun_th, gun_col) = match class {
        ClassId::Soldier | ClassId::Stalker => (0.75, 0.045, [0.10, 0.10, 0.12]),
        ClassId::Heavy => (1.05, 0.10, [0.20, 0.22, 0.20]),
        ClassId::Scout => (1.10, 0.035, [0.08, 0.08, 0.10]),
        ClassId::Engineer => (0.55, 0.07, [0.15, 0.12, 0.10]),
        ClassId::Marshal => (0.85, 0.05, [0.35, 0.30, 0.12]),
        ClassId::Vaulter => (0.40, 0.04, [0.12, 0.12, 0.14]),
        ClassId::Warden => (0.85, 0.09, [0.12, 0.12, 0.14]),
        ClassId::Knight => (0.0, 0.0, [0.1, 0.1, 0.1]),
    };
    ClassLook { gun_len, gun_th, gun_col }
}

/// Things a unit model wants drawn on top of its triangles.
#[derive(Default)]
struct UnitExtras {
    muzzle: Option<Vec3>,
    /// (hilt, tip, colour) of a laser sword.
    blade: Option<(Vec3, Vec3, u32)>,
}

/// Pose parameters for `push_unit`.
#[derive(Clone, Copy)]
struct Pose {
    yaw: f32,
    pitch: f32,
    swing: f32,
    /// Leg swing, metres.
    walk: f32,
    /// Forward somersault angle (rolling), radians.
    tumble: f32,
}

/// Blocky infantry model, full detail.
fn push_unit(m: &mut Mesh, base: Vec3, pose: Pose, team: u8, class: ClassId, out: &mut UnitExtras) {
    let t = team as usize;
    let Pose { yaw, pitch, swing, walk, tumble } = pose;
    let f = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
    let r = Vec3::new(-yaw.sin(), yaw.cos(), 0.0);
    let u = Vec3::new(0.0, 0.0, 1.0);
    // rotate the body frame about the right axis for the somersault
    let (ct, st) = (tumble.cos(), tumble.sin());
    let (f2, u2) = (f * ct - u * st, u * ct + f * st);
    let ax = [f2, r, u2];
    let pivot = base + u * 0.9;
    let lp = |a: f32, b: f32, c: f32| pivot + f2 * a + r * b + u2 * (c - 0.9);
    let (armor, dark, accent) = (TEAM_ARMOR[t], TEAM_DARK[t], TEAM_ACCENT[t]);
    let knight = class == ClassId::Knight;
    let s = match class {
        ClassId::Heavy | ClassId::Warden => 1.22,
        ClassId::Scout | ClassId::Stalker | ClassId::Vaulter => 0.93,
        _ => 1.0,
    };
    let (armor, dark, accent) = if knight {
        if t == 0 {
            ([0.92, 0.92, 0.88], [0.55, 0.52, 0.45], [0.9, 0.75, 0.25])
        } else {
            ([0.14, 0.12, 0.14], [0.08, 0.07, 0.09], [0.72, 0.10, 0.10])
        }
    } else {
        (armor, dark, accent)
    };
    let body_armor = if class == ClassId::Stalker { scale(armor, 0.55) } else { armor };

    if knight {
        // long robe instead of legs
        m.obox(lp(walk * 0.3, 0.0, 0.5), ax, [0.2, 0.27, 0.5], dark);
        m.obox(lp(0.0, 0.0, 0.98), ax, [0.17, 0.24, 0.07], accent); // belt
    } else {
        for side in [-1.0f32, 1.0] {
            m.obox(lp(walk * side * 0.5, side * 0.13 * s, 0.43), ax, [0.10, 0.09 * s, 0.43], dark);
            m.obox(lp(walk * side * 0.5 + 0.05, side * 0.13 * s, 0.07), ax, [0.15, 0.1 * s, 0.07], scale(dark, 0.7));
        }
        m.obox(lp(0.0, 0.0, 0.92), ax, [0.14, 0.2 * s, 0.1], dark);
    }
    m.obox(lp(0.0, 0.0, 1.22), ax, [0.17 * s, 0.26 * s, 0.30], body_armor);
    m.obox(lp(0.15 * s, 0.0, 1.28), ax, [0.04, 0.17 * s, 0.14], accent);
    m.obox(lp(0.02, 0.0, 1.66), ax, [0.12, 0.12, 0.13], body_armor);
    m.obox(lp(0.13, 0.0, 1.68), ax, [0.03, 0.10, 0.04], [0.04, 0.06, 0.09]);
    if knight {
        m.obox(lp(-0.1, 0.0, 1.72), ax, [0.14, 0.17, 0.17], dark); // hood
    }
    m.obox(lp(0.2, 0.31 * s, 1.2), ax, [0.2, 0.06, 0.07], dark);
    m.obox(lp(0.22, -0.2, 1.17), ax, [0.2, 0.06, 0.07], dark);

    if knight {
        // laser sword: sweeps right-to-left while swinging, otherwise held low and forward
        let grip = lp(0.25, 0.28, 1.15);
        let (sy, sp) = if swing > 0.0 { (yaw + (swing / 0.35 - 0.5) * 2.6, pitch * 0.3) } else { (yaw + 0.25, pitch * 0.4 - 0.45) };
        let bf = Vec3::from_angles(sy, sp);
        let br = Vec3::new(-sy.sin(), sy.cos(), 0.0);
        let bu = bf.cross(br);
        m.obox(grip, [bf, br, bu], [0.12, 0.03, 0.03], [0.2, 0.2, 0.22]);
        let col = rgb(BLADE[t]);
        m.obox(grip + bf * 0.82, [bf, br, bu], [0.7, 0.022, 0.022], [col[0] * 1.7, col[1] * 1.7, col[2] * 1.7]);
        out.blade = Some((grip + bf * 0.12, grip + bf * 1.52, BLADE[t]));
        return;
    }

    // weapon, pointed along the aim
    let lk = look(class);
    let (wf, wu) = if tumble != 0.0 { (f2, u2) } else { (Vec3::from_angles(yaw, pitch), Vec3::from_angles(yaw, pitch).cross(r)) };
    let wbase = lp(0.1, 0.22, 1.2);
    m.obox(wbase + wf * (lk.gun_len * 0.6), [wf, r, wu], [lk.gun_len * 0.5, lk.gun_th, lk.gun_th * 1.3], lk.gun_col);
    m.obox(wbase + wf * (lk.gun_len * 0.3) + wu * (lk.gun_th * 1.6), [wf, r, wu], [lk.gun_len * 0.12, lk.gun_th * 0.6, lk.gun_th * 0.6], accent);
    out.muzzle = Some(wbase + wf * (lk.gun_len * 1.12));

    match class {
        ClassId::Engineer => m.obox(lp(-0.22, 0.0, 1.25), ax, [0.1, 0.2, 0.22], [0.95, 0.55, 0.1]),
        ClassId::Heavy => {
            m.obox(lp(0.0, 0.34 * s, 1.52), ax, [0.12, 0.1, 0.07], armor);
            m.obox(lp(0.0, -0.34 * s, 1.52), ax, [0.12, 0.1, 0.07], armor);
            m.obox(lp(-0.2, 0.0, 1.3), ax, [0.1, 0.18, 0.2], dark);
        }
        ClassId::Scout => m.obox(lp(0.08, 0.22, 1.28), [wf, r, wu], [0.1, 0.03, 0.03], [0.05, 0.05, 0.06]),
        ClassId::Marshal => {
            m.obox(lp(-0.02, 0.0, 1.86), ax, [0.12, 0.025, 0.1], [0.95, 0.8, 0.2]);
            m.obox(lp(-0.2, 0.0, 1.12), ax, [0.03, 0.22, 0.45], accent);
        }
        ClassId::Vaulter => {
            for side in [-1.0f32, 1.0] {
                m.obox(lp(-0.24, side * 0.12, 1.2), ax, [0.07, 0.06, 0.28], dark);
                m.obox(lp(-0.24, side * 0.12, 0.88), ax, [0.05, 0.05, 0.04], accent);
            }
        }
        ClassId::Warden => {
            for side in [-1.0f32, 1.0] {
                m.obox(lp(0.0, side * 0.36 * s, 1.5), ax, [0.13, 0.1, 0.07], armor);
            }
            m.obox(lp(0.2, 0.0, 1.15), ax, [0.04, 0.22, 0.26], dark);
        }
        ClassId::Stalker => {
            m.obox(lp(-0.05, 0.0, 0.7), ax, [0.15, 0.22, 0.3], scale(dark, 0.6));
            m.obox(lp(-0.04, 0.0, 1.7), ax, [0.15, 0.14, 0.15], scale(dark, 0.6));
        }
        ClassId::Soldier | ClassId::Knight => {}
    }
}

/// Distant infantry: three boxes. Very distant: one.
fn push_unit_lod(m: &mut Mesh, base: Vec3, yaw: f32, team: u8, class: ClassId, far: bool) {
    let t = team as usize;
    let f = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
    let r = Vec3::new(-yaw.sin(), yaw.cos(), 0.0);
    let ax = [f, r, Vec3::new(0.0, 0.0, 1.0)];
    let col = if class == ClassId::Knight { if t == 0 { [0.92, 0.92, 0.88] } else { [0.14, 0.12, 0.14] } } else { TEAM_ARMOR[t] };
    if far {
        m.obox(base + Vec3::new(0.0, 0.0, 0.9), ax, [0.28, 0.28, 0.9], TEAM_ACCENT[t]);
        return;
    }
    m.obox(base + Vec3::new(0.0, 0.0, 0.4), ax, [0.14, 0.2, 0.4], TEAM_DARK[t]);
    m.obox(base + Vec3::new(0.0, 0.0, 1.2), ax, [0.2, 0.27, 0.32], col);
    m.obox(base + Vec3::new(0.0, 0.0, 1.66), ax, [0.12, 0.12, 0.13], col);
    m.obox(base + f * 0.4 + r * 0.22 + Vec3::new(0.0, 0.0, 1.2), ax, [0.4, 0.05, 0.07], [0.1, 0.1, 0.12]);
}

/// Hover tank. `tilt_n` is the terrain normal under it. Returns (muzzle, engine glow positions).
#[allow(clippy::too_many_arguments)]
fn push_tank(m: &mut Mesh, base: Vec3, heading: f32, tilt_n: Vec3, ty: f32, tp: f32, team: u8, wreck: bool) -> (Vec3, [Vec3; 2]) {
    let t = team as usize;
    let n = tilt_n;
    let f0 = Vec3::new(heading.cos(), heading.sin(), 0.0);
    let f = (f0 - n * f0.dot(n)).norm();
    let r = n.cross(f);
    let ax = [f, r, n];
    let lp = |a: f32, b: f32, c: f32| base + f * a + r * b + n * c;
    let col = |c: Rgb| if wreck { scale([0.14, 0.13, 0.12], 0.8 + 0.4 * c[0]) } else { c };
    let (armor, dark, accent) = (col(TEAM_ARMOR[t]), col(TEAM_DARK[t]), col(TEAM_ACCENT[t]));

    m.obox(lp(0.0, 0.0, 0.18), ax, [1.75, 0.95, 0.16], dark);
    m.obox(lp(0.0, 0.0, 0.55), ax, [1.9, 1.0, 0.32], armor);
    m.obox(lp(1.95, 0.0, 0.46), ax, [0.4, 0.88, 0.22], armor);
    m.obox(lp(2.35, 0.0, 0.40), ax, [0.12, 0.7, 0.14], dark);
    for side in [-1.0f32, 1.0] {
        m.obox(lp(-0.1, side * 1.12, 0.56), ax, [1.5, 0.12, 0.28], accent);
        m.obox(lp(-1.95, side * 0.55, 0.58), ax, [0.28, 0.28, 0.3], dark);
    }
    let (tc, ts) = (ty.cos(), ty.sin());
    let tf = Vec3::new(tc, ts, 0.0);
    let tr = Vec3::new(-ts, tc, 0.0);
    let tu = Vec3::new(0.0, 0.0, 1.0);
    let turret = lp(-0.1, 0.0, 1.08);
    m.obox(turret, [tf, tr, tu], [0.95, 0.78, 0.27], armor);
    m.obox(turret + tu * 0.29, [tf, tr, tu], [0.55, 0.1, 0.02], accent);
    m.obox(turret + tf * 0.3 + tu * 0.12, [tf, tr, tu], [0.5, 0.45, 0.18], dark);
    let bf = if wreck { tf } else { Vec3::from_angles(ty, tp) };
    let bu = bf.cross(tr);
    m.obox(turret + bf * 1.6, [bf, tr, bu], [1.5, 0.09, 0.09], dark);
    m.obox(turret + bf * 3.05, [bf, tr, bu], [0.18, 0.14, 0.14], accent);
    (turret + bf * 3.3, [lp(-2.3, 0.55, 0.58), lp(-2.3, -0.55, 0.58)])
}

fn terrain_normal(map: &Map, p: Vec2) -> Vec3 {
    let d = 0.8;
    let dx = (map.terrain_at(p + Vec2::new(d, 0.0)) - map.terrain_at(p - Vec2::new(d, 0.0))) / (2.0 * d);
    let dy = (map.terrain_at(p + Vec2::new(0.0, d)) - map.terrain_at(p - Vec2::new(0.0, d))) / (2.0 * d);
    Vec3::new(-dx, -dy, 1.0).norm()
}

// ---------------------------------------------------------------------- frame rendering

#[derive(Clone, Copy, Debug)]
pub enum EffectKind {
    Explosion,
    /// A cone-shaped wave of Force Push travelling along `dir`.
    Push { dir: Vec2 },
    /// An expanding ring on the ground (sensor pulse, rally).
    Ring { colour: u32 },
    Spark { colour: u32 },
}

#[derive(Clone, Copy, Debug)]
pub struct Effect {
    pub pos: Vec3,
    pub age: f32,
    pub life: f32,
    pub radius: f32,
    pub kind: EffectKind,
}

impl Effect {
    pub fn explosion(pos: Vec3, radius: f32) -> Effect {
        Effect { pos, age: 0.0, life: 0.7, radius, kind: EffectKind::Explosion }
    }
}

/// First-person weapon model parameters.
#[derive(Clone, Copy, Debug)]
pub struct GunView {
    pub class: ClassId,
    pub team: u8,
    /// 0..1, recoil kick (1 right after a shot).
    pub kick: f32,
    pub flash: bool,
    /// Bob phase while walking.
    pub bob: f32,
    /// Reload progress 0..1 while reloading.
    pub reload: Option<f32>,
    /// Sword swing timer (0.35 -> 0) for Knights.
    pub swing: f32,
    /// 0..1 how far zoomed in (the weapon is hidden when scoped).
    pub zoom: f32,
}

pub struct ViewOpts {
    /// Entity whose body should not be drawn (the first-person camera owner).
    pub hide: Option<Entity>,
    pub time: f32,
    pub gun: Option<GunView>,
}

fn owner_color(st: &PostState) -> u32 {
    use crate::render::{mix, TEAM_COLOR};
    let team = if st.control < 0.0 { 0 } else { 1 };
    mix(NEUTRAL, TEAM_COLOR[team], st.control.abs())
}

/// Draw the whole 3D world from `cam`.
pub fn render_world(cv: &mut Canvas, cache: &SceneCache, game: &Game, cam: &Camera, opts: &ViewOpts, effects: &[Effect]) {
    let light = Lighting::desert();
    cv.clear_sky(cam, &light);
    for chunk in &cache.chunks {
        if sphere_visible(cam, chunk.centre, chunk.radius, FAR_CULL) {
            cv.draw_tris(cam, &light, &chunk.tris, false);
        }
    }
    cv.draw_tris(cam, &light, &cache.far, false);

    let mut solid = Mesh::default();
    let mut cloaked = Mesh::default();
    let mut flashes: Vec<Vec3> = Vec::new();
    let mut glows: Vec<(Vec3, f32, u32, f32)> = Vec::new();
    let mut shields: Vec<Vec3> = Vec::new();
    let mut blades: Vec<(Vec3, Vec3, u32)> = Vec::new();
    let map = &game.map;
    let seen = |p: Vec3, r: f32| sphere_visible(cam, p, r, 230.0);

    // ---- infantry
    for (e, (pos, body, facing, pitch, vel, team, class, life, st, cd)) in
        game.world.query::<(&Position, &Body, &Facing, &Pitch, &Velocity, &Team, &Class, &Life, &Status, &Cooldowns)>().iter()
    {
        if !matches!(life, Life::Alive) || opts.hide == Some(e) {
            continue;
        }
        let base = Vec3::from_xy(pos.0, body.z);
        if !seen(base + Vec3::new(0.0, 0.0, 1.0), 2.5) {
            continue;
        }
        let dist = (base - cam.pos).len();
        let mesh = if st.cloak > 0.0 { &mut cloaked } else { &mut solid };
        if dist > 150.0 {
            push_unit_lod(mesh, base, facing.0, team.0, class.0, true);
            continue;
        }
        if dist > 55.0 {
            push_unit_lod(mesh, base, facing.0, team.0, class.0, false);
            continue;
        }
        let speed = vel.0.len();
        let amp = (speed / 6.0).min(1.0) * 0.22;
        let walk = if body.grounded { (opts.time * 9.0 + e.id() as f32 * 1.7).sin() * amp } else { 0.1 };
        let rolling = st.roll > 0.0;
        let (yaw, tumble) = if rolling { (st.roll_dir.angle(), (1.0 - st.roll / ROLL_TIME) * std::f32::consts::TAU) } else { (facing.0, 0.0) };
        let mut ex = UnitExtras::default();
        push_unit(mesh, base, Pose { yaw, pitch: pitch.0, swing: st.swing, walk, tumble }, team.0, class.0, &mut ex);
        if cd.weapon > def(class.0).weapon.cooldown - 0.06 && !def(class.0).weapon.melee {
            flashes.extend(ex.muzzle);
        }
        blades.extend(ex.blade);
        if st.shield > 0.0 {
            shields.push(base + Vec3::new(0.0, 0.0, 1.0));
        }
        if st.dash > 0.0 && class.0 == ClassId::Vaulter {
            glows.push((base + Vec3::new(0.0, 0.0, 0.9), 0.35, 0xFFA040, 0.8));
        }
        if st.overdrive > 0.0 {
            glows.push((base + Vec3::new(0.0, 0.0, 1.2), 0.55, 0xFF8A30, 0.28));
        }
        if st.rally > 0.0 {
            glows.push((base + Vec3::new(0.0, 0.0, 0.15), 0.9, 0xFFE070, 0.22));
        }
        if st.deflected > 0.0 {
            glows.push((base + Vec3::new(0.0, 0.0, 1.3), 0.6, 0xBFF0FF, 0.7));
        }
    }

    // ---- vehicles
    for (_, (pos, body, v)) in game.world.query::<(&Position, &Body, &Vehicle)>().iter() {
        let hover = if v.hp > 0.0 { HOVER_TANK.hover + (opts.time * 2.0 + pos.0.x).sin() * 0.04 } else { 0.25 };
        let base = Vec3::from_xy(pos.0, body.z + hover);
        if !seen(base, 4.5) {
            continue;
        }
        let n = terrain_normal(map, pos.0);
        let (muzzle, engines) = push_tank(&mut solid, base, v.heading, n, v.turret_yaw, v.turret_pitch, v.team, v.hp <= 0.0);
        if v.hp > 0.0 {
            let thrust = 0.3 + 0.7 * (v.speed.abs() / HOVER_TANK.max_speed).min(1.0);
            for g in engines {
                glows.push((g, 0.22 + 0.2 * thrust, 0xFFB050, 0.9));
            }
            if v.cooldown > HOVER_TANK.weapon.cooldown - 0.07 {
                flashes.push(muzzle);
            }
            glows.push((Vec3::from_xy(pos.0, body.z + 0.1), 1.9, 0x201810, 0.35));
        } else {
            for k in 0..3 {
                let t = (opts.time * 0.6 + k as f32 / 3.0).fract();
                glows.push((base + Vec3::new(0.0, 0.0, 1.0 + t * 4.0), 0.7 + t * 1.2, 0x2A2622, 0.5 * (1.0 - t)));
            }
        }
    }

    let id = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
    // ---- mines
    for (_, (pos, body, m)) in game.world.query::<(&Position, &Body, &Mine)>().iter() {
        let c = Vec3::from_xy(pos.0, body.z + 0.06);
        if !seen(c, 1.0) {
            continue;
        }
        solid.obox(c, id, [0.26, 0.26, 0.06], [0.2, 0.2, 0.22]);
        let blink = m.arm <= 0.0 && ((opts.time * 3.0) as i32 % 2 == 0);
        solid.obox(c + Vec3::new(0.0, 0.0, 0.07), id, [0.07, 0.07, 0.03], if blink { TEAM_ACCENT[m.team as usize] } else { [0.1, 0.1, 0.1] });
    }

    // ---- grenades
    for (_, (pos, body, g)) in game.world.query::<(&Position, &Body, &Grenade)>().iter() {
        let c = Vec3::from_xy(pos.0, body.z);
        if !seen(c, 1.0) {
            continue;
        }
        solid.obox(c, id, [0.11, 0.11, 0.11], [0.16, 0.18, 0.14]);
        let hot = g.fuse < 0.8 && ((opts.time * 14.0) as i32 % 2 == 0);
        solid.obox(c + Vec3::new(0.0, 0.0, 0.12), id, [0.04, 0.04, 0.03], if hot { [1.0, 0.1, 0.05] } else { [0.4, 0.05, 0.05] });
        if g.fuse < 0.3 {
            glows.push((c, 0.5, 0xFF5030, 0.5));
        }
    }

    // ---- health and ammo packs
    for (e, (pos, body, pk)) in game.world.query::<(&Position, &Body, &Pickup)>().iter() {
        if pk.ttl < 8.0 && (opts.time * 5.0) as i32 % 2 == 0 {
            continue; // blink when about to expire
        }
        let bob = (opts.time * 3.0 + e.id() as f32).sin() * 0.08;
        let c = Vec3::from_xy(pos.0, body.z + 0.55 + bob);
        if !seen(c, 1.2) {
            continue;
        }
        let spin = opts.time * 1.6 + e.id() as f32;
        let ax = [Vec3::new(spin.cos(), spin.sin(), 0.0), Vec3::new(-spin.sin(), spin.cos(), 0.0), Vec3::new(0.0, 0.0, 1.0)];
        match pk.kind {
            PickupKind::Health => {
                solid.obox(c, ax, [0.3, 0.3, 0.2], [0.92, 0.92, 0.92]);
                solid.obox(c, ax, [0.24, 0.07, 0.205], [0.9, 0.1, 0.1]);
                solid.obox(c, ax, [0.07, 0.24, 0.205], [0.9, 0.1, 0.1]);
                glows.push((c, 0.7, 0x60FF90, 0.22));
            }
            PickupKind::Ammo => {
                solid.obox(c, ax, [0.32, 0.2, 0.18], [0.36, 0.40, 0.22]);
                solid.obox(c, ax, [0.07, 0.205, 0.185], [0.95, 0.78, 0.15]);
                glows.push((c, 0.7, 0xFFD060, 0.22));
            }
        }
    }

    cv.draw_tris(cam, &light, &solid.tris, false);
    cv.draw_tris(cam, &light, &cloaked.tris, true);

    // ---- command post rings, beacons and beams
    for (i, def) in map.posts.iter().enumerate() {
        let st = &game.posts[i];
        let col = owner_color(st);
        let top = Vec3::from_xy(def.pos, map.terrain_at(def.pos) + 4.6);
        if !sphere_visible(cam, top, POST_RADIUS + 12.0, 320.0) {
            continue;
        }
        let z = map.terrain_at(def.pos) + 0.06;
        let segs = 48;
        for k in 0..segs {
            let (a0, a1) = (k as f32 / segs as f32 * std::f32::consts::TAU, (k + 1) as f32 / segs as f32 * std::f32::consts::TAU);
            let p0 = Vec3::new(def.pos.x + a0.cos() * POST_RADIUS, def.pos.y + a0.sin() * POST_RADIUS, z);
            let p1 = Vec3::new(def.pos.x + a1.cos() * POST_RADIUS, def.pos.y + a1.sin() * POST_RADIUS, z);
            cv.draw_line3(cam, p0, p1, col, 2);
        }
        cv.draw_line3(cam, Vec3::from_xy(def.pos, top.z - 0.3), Vec3::from_xy(def.pos, top.z + 11.0), col, 2);
        cv.draw_disc3(cam, top, 0.85, col, 0.95);
        cv.draw_disc3(cam, top, 1.6, col, 0.25);
        if st.occupants[0] > 0 && st.occupants[1] > 0 && (opts.time * 4.0) as i32 % 2 == 0 {
            cv.draw_disc3(cam, top, 1.1, 0xFFE066, 0.9);
        }
    }
    for pad in &game.pads {
        if pad.vehicle.is_none() {
            if let Some(t) = game.posts[pad.post].owner {
                let c = Vec3::from_xy(pad.pos, map.terrain_at(pad.pos) + 0.5);
                cv.draw_disc3(cam, c, 0.25 + 0.2 * (pad.timer / VEHICLE_BUILD_TIME), TEAM_BOLT[t as usize], 0.8);
            }
        }
    }

    // ---- bolts and shells
    for (_, (pos, body, vel, pr)) in game.world.query::<(&Position, &Body, &Velocity, &Projectile)>().iter() {
        let p = Vec3::from_xy(pos.0, body.z);
        if !seen(p, 1.0) {
            continue;
        }
        let v = Vec3::from_xy(vel.0, body.vz);
        if pr.splash > 0.0 {
            cv.draw_line3(cam, p, p - v * 0.045, 0xFFD58A, 2);
            cv.draw_disc3(cam, p, 0.22, 0xFFB040, 0.9);
            cv.draw_disc3(cam, p, 0.5, 0xFF7A20, 0.3);
        } else {
            let col = TEAM_BOLT[pr.team as usize];
            cv.draw_line3(cam, p, p - v * 0.04, col, 2);
            cv.draw_line3(cam, p, p - v * 0.015, 0xFFFFFF, 1);
        }
    }

    // ---- laser swords, glows, shields, muzzle flashes
    for (hilt, tip, colour) in blades {
        cv.draw_line3(cam, hilt, tip, 0xFFFFFF, 2);
        for k in 1..=3 {
            let p = hilt.lerp(tip, k as f32 / 3.0);
            cv.draw_disc3(cam, p, 0.2, colour, 0.35);
        }
    }
    for (p, r, c, a) in glows {
        cv.draw_disc3(cam, p, r, c, a);
    }
    for p in shields {
        cv.draw_disc3(cam, p, 1.25, 0x66FFF0, 0.22);
    }
    for p in flashes {
        cv.draw_disc3(cam, p, 0.22, 0xFFE9A0, 0.95);
        cv.draw_disc3(cam, p, 0.5, 0xFFB060, 0.35);
    }
    // bounded: never draw more than 24 effects, nearest first
    let mut fx: Vec<&Effect> = effects.iter().collect();
    fx.sort_by(|a, b| (a.pos - cam.pos).len().total_cmp(&(b.pos - cam.pos).len()));
    for e in fx.into_iter().take(24) {
        draw_effect(cv, cam, e);
    }

    if let Some(g) = opts.gun {
        if g.zoom < 0.6 {
            draw_viewmodel(cv, cam, &light, &g);
        }
    }
}

fn draw_effect(cv: &mut Canvas, cam: &Camera, fx: &Effect) {
    let t = (fx.age / fx.life).clamp(0.0, 1.0);
    match fx.kind {
        EffectKind::Explosion => {
            let r = fx.radius * (0.35 + 0.75 * t.sqrt());
            cv.draw_disc3(cam, fx.pos, r * 1.15, 0x3A332E, 0.45 * t);
            cv.draw_disc3(cam, fx.pos, r * 0.85, 0xFF7A20, 0.8 * (1.0 - t));
            cv.draw_disc3(cam, fx.pos, r * 0.5, 0xFFE9A0, 0.95 * (1.0 - t).powi(2));
        }
        EffectKind::Push { dir } => {
            for k in 0..5 {
                let d = fx.radius * t * (0.25 + 0.75 * k as f32 / 4.0);
                let p = fx.pos + Vec3::new(dir.x * d, dir.y * d, 0.0);
                cv.draw_disc3(cam, p, 0.5 + d * 0.28, 0xB8E8FF, 0.32 * (1.0 - t));
            }
        }
        EffectKind::Ring { colour } => {
            let r = fx.radius * t;
            let segs = 40;
            for k in 0..segs {
                let (a0, a1) = (k as f32 / segs as f32 * std::f32::consts::TAU, (k + 1) as f32 / segs as f32 * std::f32::consts::TAU);
                let p0 = fx.pos + Vec3::new(a0.cos() * r, a0.sin() * r, 0.1);
                let p1 = fx.pos + Vec3::new(a1.cos() * r, a1.sin() * r, 0.1);
                cv.draw_line3(cam, p0, p1, colour, 2);
            }
        }
        EffectKind::Spark { colour } => {
            cv.draw_disc3(cam, fx.pos, 0.35 * (1.0 - t) + 0.05, colour, 0.9);
        }
    }
}

/// The player's own weapon in first person, drawn on top of the world.
pub fn draw_viewmodel(cv: &mut Canvas, cam: &Camera, light: &Lighting, g: &GunView) {
    cv.clear_depth();
    let t = g.team as usize;
    let bob = (g.bob.sin() * 0.012, (g.bob * 2.0).sin().abs() * 0.01);
    let (fwd, right, up) = (cam.fwd, cam.right, cam.up);
    let ax = [fwd, right, up];
    let mut m = Mesh::default();

    if g.class == ClassId::Knight {
        // sword held up and forward; slashes across the screen on a swing
        let sweep = if g.swing > 0.0 { (g.swing / 0.35 - 0.5) * 2.2 } else { 0.0 };
        let grip = cam.pos + fwd * 0.55 + right * (0.26 + bob.0) + up * (-0.28 + bob.1);
        let dir = (fwd * 0.9 + up * 0.55 - right * 0.1 + right * sweep).norm();
        let br = dir.cross(up).norm();
        let bu = br.cross(dir);
        m.obox(grip, [dir, br, bu], [0.1, 0.03, 0.03], [0.2, 0.2, 0.22]);
        let col = rgb(BLADE[t]);
        m.obox(grip + dir * 0.75, [dir, br, bu], [0.65, 0.02, 0.02], [col[0] * 1.7, col[1] * 1.7, col[2] * 1.7]);
        cv.draw_tris(cam, light, &m.tris, false);
        cv.draw_line3(cam, grip + dir * 0.1, grip + dir * 1.4, 0xFFFFFF, 2);
        for k in 1..=3 {
            cv.draw_disc3(cam, grip + dir * (0.45 * k as f32), 0.07, BLADE[t], 0.3);
        }
        return;
    }

    let lk = look(g.class);
    let len = lk.gun_len * 0.25 + 0.17;
    let th = lk.gun_th * 0.55 + 0.006;
    // reloading dips the weapon down and away, then brings it back
    let dip = g.reload.map_or(0.0, |p| (p * std::f32::consts::PI).sin());
    let origin = cam.pos + fwd * (0.46 - g.kick * 0.05) + right * (0.25 + bob.0 + dip * 0.05) + up * (-0.19 - g.kick * 0.01 + bob.1 - dip * 0.16);
    m.obox(origin + fwd * (len * 0.5), ax, [len * 0.5, th, th * 1.3], lk.gun_col);
    m.obox(origin + fwd * (len * 0.3) + up * (th * 1.8), ax, [len * 0.14, th * 0.5, th * 0.5], TEAM_ACCENT[t]);
    m.obox(origin - fwd * 0.04 - up * (th * 2.2 + dip * 0.04), ax, [0.05, th * 0.9, th * 1.4], scale(lk.gun_col, 1.3));
    m.obox(origin - fwd * 0.10 - up * 0.07 + right * 0.02, ax, [0.13, 0.035, 0.05], TEAM_DARK[t]);
    m.obox(origin + fwd * (len * 0.35) - up * 0.07 - right * 0.06, ax, [0.11, 0.03, 0.045], TEAM_DARK[t]);
    cv.draw_tris(cam, light, &m.tris, false);
    if g.flash {
        let muzzle = origin + fwd * (len + 0.04);
        cv.draw_disc3(cam, muzzle, 0.09, 0xFFE9A0, 0.95);
        cv.draw_disc3(cam, muzzle, 0.2, 0xFFB060, 0.4);
    }
}
