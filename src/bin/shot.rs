//! Headless 3D screenshot tool: simulate a match, then render it from a chosen camera.
//!
//!   cargo run --release --bin shot -- --time 90 --cam first --follow 3 --out shot.png
//!   cams: first | third | orbit | tank | free (with --pos x,y,z --look x,y,z)

use std::path::PathBuf;
use std::time::Instant;

use holofront::classes::def;
use holofront::cli::Common;
use holofront::components::*;
use holofront::game::{EYE_HEIGHT, DT};
use holofront::gfx::{Camera, Canvas};
use holofront::hud3d::{self, HudState};
use holofront::math::Vec3;
use holofront::scene::{self, SceneCache, ViewOpts, GunView};
use holofront::{png, Game};

fn parse3(s: &str) -> Vec3 {
    let v: Vec<f32> = s.split(',').map(|x| x.trim().parse().expect("number")).collect();
    Vec3::new(v[0], v[1], v[2])
}

fn look_at(from: Vec3, to: Vec3) -> (f32, f32) {
    let d = to - from;
    (d.y.atan2(d.x), d.z.atan2((d.x * d.x + d.y * d.y).sqrt()))
}

fn main() {
    let mut common = Common::default();
    let (mut time, mut cam_kind, mut follow) = (60.0f32, "first".to_string(), 0usize);
    let (mut out, mut w, mut h) = (PathBuf::from("shot.png"), 960usize, 540usize);
    let (mut pos, mut look) = (None::<Vec3>, None::<Vec3>);
    let (mut hud, mut bench) = (true, 0u32);
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut v = |n: &str| it.next().unwrap_or_else(|| panic!("{n} needs a value"));
        match a.as_str() {
            "--time" => time = v("--time").parse().unwrap(),
            "--cam" => cam_kind = v("--cam"),
            "--follow" => follow = v("--follow").parse().unwrap(),
            "--out" => out = PathBuf::from(v("--out")),
            "--w" => w = v("--w").parse().unwrap(),
            "--h" => h = v("--h").parse().unwrap(),
            "--pos" => pos = Some(parse3(&v("--pos"))),
            "--look" => look = Some(parse3(&v("--look"))),
            "--no-hud" => hud = false,
            "--bench" => bench = v("--bench").parse().unwrap(),
            other => {
                if !common.take(other, &mut it) {
                    panic!("unknown argument {other}");
                }
            }
        }
    }

    common.maybe_list_and_exit();
    let mut g = Game::new(common.config(64));
    let (mapw, maph) = (g.map.w as f32, g.map.h as f32);
    let pos = pos.unwrap_or(Vec3::new(mapw * 0.5, maph * 0.5 + maph * 0.65, mapw * 0.32));
    let look = look.unwrap_or(Vec3::new(mapw * 0.5, maph * 0.45, 0.0));
    while g.time < time && g.outcome.is_none() {
        g.step();
    }
    let _ = DT;

    // choose the camera
    let alive: Vec<hecs::Entity> = g.world.query::<(&Life, &Brain)>().iter().filter(|(_, (l, _))| matches!(l, Life::Alive)).map(|(e, _)| e).collect();
    let subject = alive.get(follow % alive.len().max(1)).copied();
    let mut hide = None;
    let mut gun = None;
    let (cam_pos, yaw, pitch) = match (cam_kind.as_str(), subject) {
        ("first", Some(e)) => {
            let eye = g.eye_of(e).unwrap();
            let (yaw, pitch) = (g.world.get::<&Facing>(e).unwrap().0, g.world.get::<&Pitch>(e).unwrap().0);
            hide = Some(e);
            let (class, team) = (g.world.get::<&Class>(e).unwrap().0, g.world.get::<&Team>(e).unwrap().0);
            gun = Some(GunView { class, team, kick: 0.0, flash: false, bob: 0.0, reload: None, swing: 0.0, zoom: 0.0 });
            (eye, yaw, pitch)
        }
        ("third", Some(e)) => {
            let eye = g.eye_of(e).unwrap();
            let (yaw, pitch) = (g.world.get::<&Facing>(e).unwrap().0, g.world.get::<&Pitch>(e).unwrap().0);
            let back = Vec3::from_angles(yaw, pitch) * -4.2;
            (eye + back + Vec3::new(0.0, 0.0, 0.6), yaw, pitch - 0.08)
        }
        ("tank", _) => {
            let t = g.world.query::<(&Position, &Body, &Vehicle)>().iter().filter(|(_, (_, _, v))| v.hp > 0.0).max_by_key(|(_, (_, _, v))| v.driver.is_some() as u8).map(|(_, (p, b, v))| (Vec3::from_xy(p.0, b.z), v.turret_yaw));
            let (p, yaw) = t.expect("no tank");
            let cam = p + Vec3::from_angles(yaw, 0.0) * -10.0 + Vec3::new(0.0, 0.0, 4.5);
            let (y, pt) = look_at(cam, p + Vec3::new(0.0, 0.0, 1.5));
            (cam, y, pt)
        }
        _ => {
            let (y, p) = look_at(pos, look);
            (pos, y, p)
        }
    };

    let cam = Camera::new(cam_pos, yaw, pitch, 72.0, w, h);
    let cache = SceneCache::new(&g.map, &g.pads);
    let mut cv = Canvas::new(w, h);
    let opts = ViewOpts { hide, time: g.time, gun };
    let t0 = Instant::now();
    let frames = bench.max(1);
    for _ in 0..frames {
        scene::render_world(&mut cv, &cache, &g, &cam, &opts, &[]);
    }
    let ms = t0.elapsed().as_secs_f32() * 1000.0 / frames as f32;
    if hud {
        let st = HudState::default();
        hud3d::draw_hud(&mut cv.fb, &g, &cam, &st, None);
    }
    png::write_png(&out, w, h, &cv.fb.px).expect("write png");
    let (chunks, vis_tris) = cache.visible(&cam);
    println!("rendered {}x{} in {ms:.1} ms/frame ({} static tris, {vis_tris} in {chunks} visible chunks) -> {}", w, h, cache.tri_count(), out.display());
    let _ = (def, EYE_HEIGHT);
}
