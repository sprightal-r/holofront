//! Software 3D rasterizer. No GPU, no dependencies: flat-shaded triangles with a depth buffer,
//! directional + hemispheric lighting, distance fog, a gradient sky, depth-tested 3D lines and
//! alpha-blended billboard discs. Draws into the same `Framebuffer` the 2D HUD code uses.
//!
//! Conventions: world is x = east, y = south (map rows), z = up. A camera at yaw 0 looks along +x;
//! its right-hand side is +y. Depth is stored as 1/z (bigger = nearer).

use crate::math::Vec3;
use crate::render::{alpha256, blend_u32, Framebuffer};

pub type Rgb = [f32; 3];

pub fn rgb(c: u32) -> Rgb {
    [((c >> 16) & 0xFF) as f32 / 255.0, ((c >> 8) & 0xFF) as f32 / 255.0, (c & 0xFF) as f32 / 255.0]
}

fn pack(c: Rgb) -> u32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    (q(c[0]) << 16) | (q(c[1]) << 8) | q(c[2])
}

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub pos: Vec3,
    pub fwd: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    /// Focal length in pixels.
    pub focal: f32,
    pub cx: f32,
    pub cy: f32,
    pub near: f32,
}

impl Camera {
    pub fn new(pos: Vec3, yaw: f32, pitch: f32, vfov_deg: f32, w: usize, h: usize) -> Camera {
        let fwd = Vec3::from_angles(yaw, pitch);
        let right = Vec3::new(-yaw.sin(), yaw.cos(), 0.0);
        let up = fwd.cross(right);
        let focal = (h as f32 * 0.5) / (vfov_deg.to_radians() * 0.5).tan();
        Camera { pos, fwd, right, up, yaw, pitch, focal, cx: w as f32 * 0.5, cy: h as f32 * 0.5, near: 0.1 }
    }

    /// World -> camera space (x right, y up, z forward).
    pub fn to_cam(&self, p: Vec3) -> Vec3 {
        let d = p - self.pos;
        Vec3::new(d.dot(self.right), d.dot(self.up), d.dot(self.fwd))
    }

    pub fn project(&self, c: Vec3) -> (f32, f32) {
        (self.cx + c.x / c.z * self.focal, self.cy - c.y / c.z * self.focal)
    }

    /// Screen position and view-space depth of a world point, if it is in front of the camera.
    pub fn to_screen(&self, p: Vec3) -> Option<(f32, f32, f32)> {
        let c = self.to_cam(p);
        (c.z > self.near).then(|| {
            let (x, y) = self.project(c);
            (x, y, c.z)
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Tri {
    pub p: [Vec3; 3],
    /// Outward face normal (unit): used for lighting and back-face culling.
    pub n: Vec3,
    pub albedo: Rgb,
}

#[derive(Clone, Copy, Debug)]
pub struct Lighting {
    /// Unit vector pointing *towards* the sun.
    pub sun: Vec3,
    pub sun_col: Rgb,
    pub sky_ambient: Rgb,
    pub ground_ambient: Rgb,
    pub fog_col: Rgb,
    pub fog_dist: f32,
}

impl Lighting {
    pub fn desert() -> Lighting {
        Lighting {
            sun: Vec3::new(-0.45, -0.35, 0.82).norm(),
            sun_col: [0.74, 0.68, 0.58],
            sky_ambient: [0.50, 0.55, 0.65],
            ground_ambient: [0.30, 0.25, 0.20],
            fog_col: [0.78, 0.70, 0.58],
            fog_dist: 300.0,
        }
    }

    pub fn shade(&self, n: Vec3, albedo: Rgb, dist: f32) -> u32 {
        let ndl = n.dot(self.sun).max(0.0);
        let hemi = 0.5 + 0.5 * n.z;
        let f = 1.0 - (-(dist / self.fog_dist).powi(2)).exp();
        let mut out = [0.0; 3];
        for i in 0..3 {
            let lit = albedo[i] * (self.sky_ambient[i] * hemi + self.ground_ambient[i] * (1.0 - hemi) + self.sun_col[i] * ndl);
            out[i] = lit + (self.fog_col[i] - lit) * f;
        }
        pack(out)
    }
}

pub struct Canvas {
    pub fb: Framebuffer,
    /// 1/z per pixel; 0 = nothing drawn (infinitely far).
    pub depth: Vec<f32>,
}

#[derive(Clone, Copy)]
struct SV {
    x: f32,
    y: f32,
    iz: f32,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas {
        Canvas { fb: Framebuffer::new(w, h), depth: vec![0.0; w * h] }
    }

    pub fn w(&self) -> usize {
        self.fb.w
    }
    pub fn h(&self) -> usize {
        self.fb.h
    }

    pub fn clear_depth(&mut self) {
        self.depth.iter_mut().for_each(|d| *d = 0.0);
    }

    /// Fill with a vertical sky gradient (constant per row for a roll-free camera) and a
    /// hazy horizon; also resets the depth buffer.
    pub fn clear_sky(&mut self, cam: &Camera, light: &Lighting) {
        let (w, h) = (self.fb.w, self.fb.h);
        let zenith = [0.22, 0.38, 0.72];
        let horizon = light.fog_col;
        for y in 0..h {
            let elev = cam.pitch + ((cam.cy - (y as f32 + 0.5)) / cam.focal).atan();
            let col = if elev >= 0.0 {
                let t = elev.sin().clamp(0.0, 1.0).powf(0.55);
                [horizon[0] + (zenith[0] - horizon[0]) * t, horizon[1] + (zenith[1] - horizon[1]) * t, horizon[2] + (zenith[2] - horizon[2]) * t]
            } else {
                // below the horizon: haze that gets darker toward the feet
                let t = (-elev * 1.4).clamp(0.0, 1.0);
                [horizon[0] * (1.0 - 0.35 * t), horizon[1] * (1.0 - 0.35 * t), horizon[2] * (1.0 - 0.35 * t)]
            };
            let c = pack(col);
            self.fb.px[y * w..(y + 1) * w].iter_mut().for_each(|p| *p = c);
        }
        self.clear_depth();
        // sun disc
        let to_sun = cam.to_cam(cam.pos + light.sun * 100.0);
        if to_sun.z > 0.5 {
            let (sx, sy) = cam.project(to_sun);
            let r = cam.focal * 0.045;
            self.fb.blend_disc(sx, sy, r * 2.6, 0xFFF1C8, 0.25);
            self.fb.disc(sx, sy, r, 0xFFF7DD);
        }
    }

    /// Draw lit triangles. Back faces (relative to the outward normal) are culled.
    pub fn draw_tris(&mut self, cam: &Camera, light: &Lighting, tris: &[Tri], dither: bool) {
        for t in tris {
            let to_eye = cam.pos - t.p[0];
            if t.n.dot(to_eye) <= 0.0 {
                continue;
            }
            let c = [cam.to_cam(t.p[0]), cam.to_cam(t.p[1]), cam.to_cam(t.p[2])];
            let near = cam.near;
            if c.iter().all(|v| v.z < near) {
                continue;
            }
            // cheap frustum reject: all three vertices outside the same side plane
            let fx = cam.cx / cam.focal;
            let fy = cam.cy / cam.focal;
            if c.iter().all(|v| v.x > v.z * fx) || c.iter().all(|v| v.x < -v.z * fx) || c.iter().all(|v| v.y > v.z * fy) || c.iter().all(|v| v.y < -v.z * fy) {
                continue;
            }
            let centroid_z = (c[0].z + c[1].z + c[2].z) * (1.0 / 3.0);
            let dist = Vec3::new((c[0].x + c[1].x + c[2].x) / 3.0, (c[0].y + c[1].y + c[2].y) / 3.0, centroid_z).len();
            let color = light.shade(t.n, t.albedo, dist);
            self.raster_cam_tri(cam, c, color, dither);
        }
    }

    fn raster_cam_tri(&mut self, cam: &Camera, c: [Vec3; 3], color: u32, dither: bool) {
        // Sutherland-Hodgman against the near plane
        let near = cam.near;
        let mut poly = [Vec3::ZERO; 4];
        let mut n = 0;
        for i in 0..3 {
            let (a, b) = (c[i], c[(i + 1) % 3]);
            let (ain, bin) = (a.z >= near, b.z >= near);
            if ain {
                poly[n] = a;
                n += 1;
            }
            if ain != bin {
                let t = (near - a.z) / (b.z - a.z);
                poly[n] = a.lerp(b, t);
                n += 1;
            }
        }
        if n < 3 {
            return;
        }
        let sv = |v: Vec3| {
            let (x, y) = cam.project(v);
            SV { x, y, iz: 1.0 / v.z }
        };
        let first = sv(poly[0]);
        for i in 1..n - 1 {
            self.raster_screen(first, sv(poly[i]), sv(poly[i + 1]), color, dither);
        }
    }

    fn raster_screen(&mut self, a: SV, b: SV, c: SV, color: u32, dither: bool) {
        let det = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
        if det.abs() < 1e-5 {
            return;
        }
        let dzdx = ((b.iz - a.iz) * (c.y - a.y) - (c.iz - a.iz) * (b.y - a.y)) / det;
        let dzdy = ((c.iz - a.iz) * (b.x - a.x) - (b.iz - a.iz) * (c.x - a.x)) / det;
        let mut v = [a, b, c];
        v.sort_by(|p, q| p.y.total_cmp(&q.y));
        let (w, h) = (self.fb.w as i32, self.fb.h as i32);
        let y_start = ((v[0].y - 0.5).ceil() as i32).max(0);
        let y_end = ((v[2].y - 0.5).ceil() as i32).min(h);
        for y in y_start..y_end {
            let yc = y as f32 + 0.5;
            let xa = edge_x(v[0], v[2], yc);
            let xb = if yc < v[1].y { edge_x(v[0], v[1], yc) } else { edge_x(v[1], v[2], yc) };
            let (l, r) = if xa < xb { (xa, xb) } else { (xb, xa) };
            let xs = ((l - 0.5).ceil() as i32).max(0);
            let xe = ((r - 0.5).ceil() as i32).min(w);
            if xs >= xe {
                continue;
            }
            let mut iz = a.iz + dzdx * (xs as f32 + 0.5 - a.x) + dzdy * (yc - a.y);
            let row = (y * w) as usize;
            for x in xs..xe {
                let idx = row + x as usize;
                if iz > self.depth[idx] && (!dither || (x + y) & 1 == 0) {
                    self.depth[idx] = iz;
                    self.fb.px[idx] = color;
                }
                iz += dzdx;
            }
        }
    }

    /// Depth-tested 3D line, `thick` = 1 (single pixel) or 2 (plus-shaped, 3 px).
    pub fn draw_line3(&mut self, cam: &Camera, a: Vec3, b: Vec3, color: u32, thick: i32) {
        let (mut ca, mut cb) = (cam.to_cam(a), cam.to_cam(b));
        let near = cam.near;
        if ca.z < near && cb.z < near {
            return;
        }
        if ca.z < near {
            ca = ca.lerp(cb, (near - ca.z) / (cb.z - ca.z));
        } else if cb.z < near {
            cb = cb.lerp(ca, (near - cb.z) / (ca.z - cb.z));
        }
        let (x0, y0) = cam.project(ca);
        let (x1, y1) = cam.project(cb);
        let (iz0, iz1) = (1.0 / ca.z, 1.0 / cb.z);
        let steps = (x1 - x0).abs().max((y1 - y0).abs()).ceil().min(4000.0) as i32;
        if steps == 0 {
            return;
        }
        let (w, h) = (self.fb.w as i32, self.fb.h as i32);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let (x, y) = ((x0 + (x1 - x0) * t) as i32, (y0 + (y1 - y0) * t) as i32);
            let iz = iz0 + (iz1 - iz0) * t;
            let offsets: &[(i32, i32)] = if thick > 1 { &[(0, 0), (1, 0), (0, 1), (-1, 0), (0, -1)] } else { &[(0, 0)] };
            for (dx, dy) in offsets {
                let (px, py) = (x + dx, y + dy);
                if px >= 0 && py >= 0 && px < w && py < h {
                    let idx = (py * w + px) as usize;
                    if iz * 1.004 > self.depth[idx] {
                        self.fb.px[idx] = color;
                    }
                }
            }
        }
    }

    /// Alpha-blended, depth-tested billboard disc of world-space `radius`.
    ///
    /// Cost is bounded: the on-screen radius is clamped, a disc the camera is inside fades out
    /// (so a nearby explosion can't flood the screen), and big discs are filled as 2x2 blocks.
    pub fn draw_disc3(&mut self, cam: &Camera, centre: Vec3, radius: f32, color: u32, alpha: f32) {
        let c = cam.to_cam(centre);
        if c.z < cam.near * 2.0 {
            return;
        }
        let (sx, sy) = cam.project(c);
        let (w, h) = (self.fb.w as i32, self.fb.h as i32);
        let max_r = h as f32 * 0.75;
        let r = (radius * cam.focal / c.z).clamp(0.8, max_r);
        if sx + r < 0.0 || sy + r < 0.0 || sx - r > w as f32 || sy - r > h as f32 {
            return;
        }
        // being inside the sphere: fade rather than fill the whole screen
        let inside = (c.z / radius.max(0.01)).clamp(0.0, 1.0);
        let a256 = alpha256(alpha * if inside < 1.0 { inside * inside } else { 1.0 });
        if a256 == 0 {
            return;
        }
        let rim = a256 / 2;
        let iz = 1.0 / c.z;
        let step: i32 = if r > 40.0 { 2 } else { 1 };
        let r2 = r * r;
        let rim2 = r2 * 0.6;
        let y0 = ((sy - r).floor() as i32).max(0);
        let y1 = ((sy + r).ceil() as i32).min(h - 1);
        let mut y = y0 - (y0 % step);
        while y <= y1 {
            let dy = y as f32 + 0.5 * step as f32 - sy;
            let hw2 = r2 - dy * dy;
            if hw2 > 0.0 {
                let hw = hw2.sqrt();
                let xs = ((sx - hw).floor() as i32).max(0);
                let xe = ((sx + hw).ceil() as i32).min(w - 1);
                let mut x = xs - (xs % step);
                while x <= xe {
                    let idx = (y * w + x) as usize;
                    if iz * 1.02 > self.depth[idx] {
                        let dx = x as f32 + 0.5 * step as f32 - sx;
                        let a = if dx * dx + dy * dy > rim2 { rim } else { a256 };
                        for oy in 0..step {
                            for ox in 0..step {
                                let (px, py) = (x + ox, y + oy);
                                if px < w && py < h && px >= 0 && py >= 0 {
                                    let i = (py * w + px) as usize;
                                    self.fb.px[i] = blend_u32(self.fb.px[i], color, a);
                                }
                            }
                        }
                    }
                    x += step;
                }
            }
            y += step;
        }
    }
}

fn edge_x(a: SV, b: SV, y: f32) -> f32 {
    if (b.y - a.y).abs() < 1e-9 {
        a.x
    } else {
        a.x + (b.x - a.x) * ((y - a.y) / (b.y - a.y))
    }
}

// ---------------------------------------------------------------------- mesh building

#[derive(Default)]
pub struct Mesh {
    pub tris: Vec<Tri>,
}

impl Mesh {
    pub fn clear(&mut self) {
        self.tris.clear();
    }

    pub fn tri(&mut self, a: Vec3, b: Vec3, c: Vec3, n: Vec3, albedo: Rgb) {
        self.tris.push(Tri { p: [a, b, c], n, albedo });
    }

    /// Quad with an explicit outward normal (winding is irrelevant to the rasterizer).
    pub fn quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, n: Vec3, albedo: Rgb) {
        self.tri(a, b, c, n, albedo);
        self.tri(a, c, d, n, albedo);
    }

    /// Oriented box: `axes` are orthonormal, `half` are half-extents along them.
    pub fn obox(&mut self, centre: Vec3, axes: [Vec3; 3], half: [f32; 3], albedo: Rgb) {
        for i in 0..3 {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            for s in [-1.0f32, 1.0] {
                let n = axes[i] * s;
                let fc = centre + n * half[i];
                let (u, v) = (axes[j] * half[j], axes[k] * half[k]);
                self.quad(fc - u - v, fc + u - v, fc + u + v, fc - u + v, n, albedo);
            }
        }
    }

    /// Axis-aligned box from min/max corners.
    pub fn aabb(&mut self, min: Vec3, max: Vec3, albedo: Rgb) {
        let c = (min + max) * 0.5;
        let h = (max - min) * 0.5;
        self.obox(c, [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)], [h.x, h.y, h.z], albedo);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam() -> Camera {
        Camera::new(Vec3::ZERO, 0.0, 0.0, 70.0, 200, 100)
    }

    #[test]
    fn camera_basis_is_orthonormal_and_right_is_south_when_facing_east() {
        let c = cam();
        assert!((c.fwd.dot(c.right)).abs() < 1e-6 && (c.fwd.dot(c.up)).abs() < 1e-6 && (c.right.dot(c.up)).abs() < 1e-6);
        assert!((c.right.y - 1.0).abs() < 1e-6, "right should be +y (south) at yaw 0");
        assert!((c.up.z - 1.0).abs() < 1e-6);
        let c = Camera::new(Vec3::ZERO, 0.4, 0.3, 70.0, 200, 100);
        assert!((c.up.len() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn projection_puts_points_where_they_belong() {
        let c = cam();
        let (x, y, z) = c.to_screen(Vec3::new(10.0, 0.0, 0.0)).unwrap();
        assert!((x - 100.0).abs() < 1e-3 && (y - 50.0).abs() < 1e-3 && (z - 10.0).abs() < 1e-5);
        let (xr, _, _) = c.to_screen(Vec3::new(10.0, 3.0, 0.0)).unwrap();
        assert!(xr > 100.0, "south of an east-facing camera is on the right");
        let (_, yu, _) = c.to_screen(Vec3::new(10.0, 0.0, 3.0)).unwrap();
        assert!(yu < 50.0, "above is toward the top of the screen");
        assert!(c.to_screen(Vec3::new(-5.0, 0.0, 0.0)).is_none(), "behind the camera");
    }

    fn quad_at(m: &mut Mesh, x: f32, col: Rgb) {
        // a big wall facing the camera at distance x
        m.quad(Vec3::new(x, -20.0, -20.0), Vec3::new(x, 20.0, -20.0), Vec3::new(x, 20.0, 20.0), Vec3::new(x, -20.0, 20.0), Vec3::new(-1.0, 0.0, 0.0), col);
    }

    #[test]
    fn nearer_surfaces_win_regardless_of_draw_order() {
        let light = Lighting { sun_col: [0.0; 3], sky_ambient: [1.0; 3], ground_ambient: [1.0; 3], fog_dist: 1e9, ..Lighting::desert() };
        let c = cam();
        for order in [[5.0f32, 10.0], [10.0, 5.0]] {
            let mut cv = Canvas::new(200, 100);
            cv.clear_sky(&c, &light);
            for x in order {
                let mut m = Mesh::default();
                quad_at(&mut m, x, if x < 7.0 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] });
                cv.draw_tris(&c, &light, &m.tris, false);
            }
            assert_eq!(cv.fb.px[50 * 200 + 100], 0xFF0000, "near red wall must cover far blue wall (order {order:?})");
        }
    }

    #[test]
    fn back_faces_are_culled_and_front_faces_are_drawn() {
        let light = Lighting { sun_col: [0.0; 3], sky_ambient: [1.0; 3], ground_ambient: [1.0; 3], fog_dist: 1e9, ..Lighting::desert() };
        let c = cam();
        let mut cv = Canvas::new(200, 100);
        cv.clear_sky(&c, &light);
        let sky = cv.fb.px[50 * 200 + 100];
        let mut m = Mesh::default();
        // same quad, normal pointing away from the camera
        m.quad(Vec3::new(5.0, -20.0, -20.0), Vec3::new(5.0, 20.0, -20.0), Vec3::new(5.0, 20.0, 20.0), Vec3::new(5.0, -20.0, 20.0), Vec3::new(1.0, 0.0, 0.0), [1.0, 0.0, 0.0]);
        cv.draw_tris(&c, &light, &m.tris, false);
        assert_eq!(cv.fb.px[50 * 200 + 100], sky, "back face must not draw");
    }

    #[test]
    fn triangles_crossing_the_near_plane_are_clipped_not_dropped() {
        let light = Lighting { sun_col: [0.0; 3], sky_ambient: [1.0; 3], ground_ambient: [1.0; 3], fog_dist: 1e9, ..Lighting::desert() };
        let c = cam();
        let mut cv = Canvas::new(200, 100);
        cv.clear_sky(&c, &light);
        // a floor under the camera that extends from behind it to far ahead
        let mut m = Mesh::default();
        m.quad(Vec3::new(-50.0, -50.0, -2.0), Vec3::new(50.0, -50.0, -2.0), Vec3::new(50.0, 50.0, -2.0), Vec3::new(-50.0, 50.0, -2.0), Vec3::new(0.0, 0.0, 1.0), [0.0, 1.0, 0.0]);
        cv.draw_tris(&c, &light, &m.tris, false);
        assert_eq!(cv.fb.px[95 * 200 + 100], 0x00FF00, "floor at the bottom of the screen");
        assert_ne!(cv.fb.px[5 * 200 + 100], 0x00FF00, "sky above the horizon");
    }

    #[test]
    fn fog_blends_toward_the_fog_colour_with_distance() {
        let l = Lighting::desert();
        let near = l.shade(Vec3::new(0.0, 0.0, 1.0), [0.2, 0.2, 0.2], 1.0);
        let far = l.shade(Vec3::new(0.0, 0.0, 1.0), [0.2, 0.2, 0.2], 900.0);
        let fog = pack(l.fog_col);
        let chan_diff = |a: u32, b: u32| (0..3).map(|i| (((a >> (8 * i)) & 0xFF) as i32 - ((b >> (8 * i)) & 0xFF) as i32).abs()).max().unwrap();
        assert!(chan_diff(far, fog) <= 2, "far surfaces should be (almost) pure fog colour");
        assert!(chan_diff(near, fog) > 20, "near surfaces keep their own colour");
    }

    #[test]
    fn lines_respect_depth_and_discs_blend() {
        let light = Lighting { sun_col: [0.0; 3], sky_ambient: [1.0; 3], ground_ambient: [1.0; 3], fog_dist: 1e9, ..Lighting::desert() };
        let c = cam();
        let mut cv = Canvas::new(200, 100);
        cv.clear_sky(&c, &light);
        let mut m = Mesh::default();
        quad_at(&mut m, 5.0, [0.0, 0.0, 1.0]);
        cv.draw_tris(&c, &light, &m.tris, false);
        cv.draw_line3(&c, Vec3::new(10.0, -2.0, 0.0), Vec3::new(10.0, 2.0, 0.0), 0xFFFFFF, 1);
        assert_eq!(cv.fb.px[50 * 200 + 100], 0x0000FF, "line behind the wall is hidden");
        cv.draw_line3(&c, Vec3::new(3.0, -2.0, 0.0), Vec3::new(3.0, 2.0, 0.0), 0xFFFFFF, 1);
        assert_eq!(cv.fb.px[50 * 200 + 100], 0xFFFFFF, "line in front shows");
        let before = cv.fb.px[20 * 200 + 20];
        cv.draw_disc3(&c, Vec3::new(3.0, -2.0, 1.2), 0.5, 0xFF0000, 0.5);
        assert!(cv.fb.px.iter().any(|&p| p != before && (p >> 16) & 0xFF > 0x80), "a blended disc should have drawn somewhere");
    }

    #[test]
    fn obox_builds_twelve_triangles_with_outward_normals() {
        let mut m = Mesh::default();
        m.aabb(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 2.0), [1.0; 3]);
        assert_eq!(m.tris.len(), 12);
        let centre = Vec3::new(1.0, 1.0, 1.0);
        for t in &m.tris {
            assert!(t.n.dot(t.p[0] - centre) > 0.0, "normal must point away from the centre");
        }
    }
}
