//! Renderer integration tests: the 3D view of a real game, HUD, determinism.

use holofront::components::*;
use holofront::gfx::{Camera, Canvas};
use holofront::hud3d::{self, HudState};
use holofront::math::{Vec2, Vec3};
use holofront::scene::{self, SceneCache, ViewOpts};
use holofront::{Config, Game};

fn game_at(seed: u64, secs: f32) -> Game {
    let mut g = Game::new(Config { seed, ..Config::default() });
    while g.time < secs {
        g.step();
    }
    g
}

fn render(g: &Game, cache: &SceneCache, cam: &Camera, w: usize, h: usize) -> Canvas {
    let mut cv = Canvas::new(w, h);
    scene::render_world(&mut cv, cache, g, cam, &ViewOpts { hide: None, time: g.time, gun: None }, &[]);
    cv
}

fn overview(w: usize, h: usize) -> Camera {
    let (from, to) = (Vec3::new(48.0, 95.0, 45.0), Vec3::new(48.0, 32.0, 0.0));
    let d = to - from;
    Camera::new(from, d.y.atan2(d.x), d.z.atan2((d.x * d.x + d.y * d.y).sqrt()), 72.0, w, h)
}

#[test]
fn the_static_world_has_a_sensible_triangle_budget() {
    let g = Game::new(Config::default());
    let cache = SceneCache::new(&g.map, &g.pads);
    let n = cache.tri_count();
    assert!((10_000..60_000).contains(&n), "{n} static triangles");
}

#[test]
fn a_frame_has_sky_above_ground_below_and_real_geometry_in_between() {
    let g = game_at(3, 20.0);
    let cache = SceneCache::new(&g.map, &g.pads);
    let cam = overview(320, 180);
    let cv = render(&g, &cache, &cam, 320, 180);
    let top = cv.fb.px[2 * 320 + 160];
    let uniq: std::collections::HashSet<u32> = cv.fb.px.iter().copied().collect();
    assert!(uniq.len() > 200, "image is nearly flat: {} distinct colours", uniq.len());
    // sky pixels have no depth written; the arena floor does
    assert_eq!(cv.depth[2 * 320 + 160], 0.0, "top-centre should be sky (colour {top:06x})");
    assert!(cv.depth[170 * 320 + 160] > 0.0, "bottom-centre should hit the arena");
    let covered = cv.depth.iter().filter(|&&d| d > 0.0).count();
    assert!(covered * 100 / cv.depth.len() > 35, "only {}% of the frame is geometry", covered * 100 / cv.depth.len());
}

#[test]
fn rendering_is_deterministic() {
    let g = game_at(5, 30.0);
    let cache = SceneCache::new(&g.map, &g.pads);
    let cam = overview(240, 135);
    let (a, b) = (render(&g, &cache, &cam, 240, 135), render(&g, &cache, &cam, 240, 135));
    assert_eq!(a.fb.px, b.fb.px);
}

#[test]
fn a_unit_standing_in_front_of_the_camera_changes_the_picture() {
    let mut g = Game::new(Config { seed: 1, bots_per_team: 2, vehicles: false, ..Config::default() });
    for _ in 0..3 {
        g.step();
    }
    let cache = SceneCache::new(&g.map, &g.pads);
    // park every unit far away, then bring one in front of a ground-level camera
    let ids: Vec<_> = g.world.query::<&Team>().iter().map(|(e, _)| e).collect();
    for &e in &ids {
        g.world.get::<&mut Position>(e).unwrap().0 = Vec2::new(8.0, 8.0);
    }
    let spot = Vec2::new(48.0, 32.0);
    let eye = Vec3::new(spot.x - 8.0, spot.y, g.map.terrain_at(spot) + 1.65);
    let cam = Camera::new(eye, 0.0, 0.0, 72.0, 200, 120);
    let before = render(&g, &cache, &cam, 200, 120);
    {
        let e = ids[0];
        g.world.get::<&mut Position>(e).unwrap().0 = spot;
        g.world.get::<&mut Body>(e).unwrap().z = g.map.terrain_at(spot);
    }
    let after = render(&g, &cache, &cam, 200, 120);
    let diff = before.fb.px.iter().zip(&after.fb.px).filter(|(a, b)| a != b).count();
    // focal ~83 px: a 1.8 m x 0.6 m figure at 8 m is roughly 19 x 6 px
    assert!(diff > 40, "an 8 m-away soldier should cover some pixels ({diff} changed)");
    assert!(diff < 200 * 120 / 2, "...but not half the screen ({diff})");
}

#[test]
fn hiding_the_owner_removes_their_body_from_first_person() {
    let g = game_at(2, 25.0);
    let cache = SceneCache::new(&g.map, &g.pads);
    let me = g.world.query::<(&Brain, &Life)>().iter().find(|(_, (_, l))| matches!(l, Life::Alive)).map(|(e, _)| e).unwrap();
    // a third-person camera 2.5 m behind them sees them; hiding removes the figure
    let pos = g.world.get::<&Position>(me).unwrap().0;
    let z = g.world.get::<&Body>(me).unwrap().z;
    let yaw = g.world.get::<&Facing>(me).unwrap().0;
    let cam = Camera::new(Vec3::from_xy(pos, z + 1.8) - Vec3::from_angles(yaw, 0.0) * 2.5, yaw, 0.0, 72.0, 200, 120);
    let mut shown = Canvas::new(200, 120);
    scene::render_world(&mut shown, &cache, &g, &cam, &ViewOpts { hide: None, time: g.time, gun: None }, &[]);
    let mut hidden = Canvas::new(200, 120);
    scene::render_world(&mut hidden, &cache, &g, &cam, &ViewOpts { hide: Some(me), time: g.time, gun: None }, &[]);
    let diff = shown.fb.px.iter().zip(&hidden.fb.px).filter(|(a, b)| a != b).count();
    assert!(diff > 100, "own body should be visible in third person ({diff})");
}

#[test]
fn the_hud_draws_and_the_radar_shows_the_map() {
    let g = game_at(4, 40.0);
    let cache = SceneCache::new(&g.map, &g.pads);
    let cam = overview(960, 540);
    let mut cv = render(&g, &cache, &cam, 960, 540);
    let plain = cv.fb.px.clone();
    hud3d::draw_hud(&mut cv.fb, &g, &cam, &HudState::default(), None);
    let changed = plain.iter().zip(&cv.fb.px).filter(|(a, b)| a != b).count();
    assert!(changed > 20_000, "HUD should overlay tickets, radar, crosshair ({changed} px)");
    // radar lives in the bottom-left corner: it must contain both wall and floor shades
    let (r, p) = (72usize, 2usize);
    let (cx, cy) = (6 * p + r, 540 - 6 * p - r);
    let mut shades = std::collections::HashSet::new();
    for y in (cy - 40)..(cy + 40) {
        for x in (cx - 40)..(cx + 40) {
            shades.insert(cv.fb.px[y * 960 + x]);
        }
    }
    assert!(shades.len() >= 3, "radar should show terrain detail");
}

#[test]
fn crosshair_detects_enemies_in_the_line_of_fire() {
    let mut g = Game::new(Config { seed: 1, bots_per_team: 2, vehicles: false, ..Config::default() });
    for _ in 0..3 {
        g.step();
    }
    let ids: Vec<(hecs::Entity, u8)> = g.world.query::<&Team>().iter().map(|(e, t)| (e, t.0)).collect();
    for &(e, _) in &ids {
        g.world.get::<&mut Position>(e).unwrap().0 = Vec2::new(8.0, 8.0);
    }
    let enemy = ids.iter().find(|x| x.1 == 1).unwrap().0;
    let spot = Vec2::new(48.0, 32.0);
    g.world.get::<&mut Position>(enemy).unwrap().0 = spot;
    g.world.get::<&mut Body>(enemy).unwrap().z = g.map.terrain_at(spot);
    let z = g.map.terrain_at(spot) + 1.65;
    let origin = Vec3::new(40.0, 32.0, z);
    assert!(hud3d::enemy_in_sights(&g, origin, Vec3::new(1.0, 0.0, -0.1).norm(), 70.0, 0));
    assert!(!hud3d::enemy_in_sights(&g, origin, Vec3::new(1.0, 0.4, 0.0).norm(), 70.0, 0), "aimed beside them");
    assert!(!hud3d::enemy_in_sights(&g, origin, Vec3::new(1.0, 0.0, -0.1).norm(), 70.0, 1), "own team is never hot");
}

#[test]
fn a_full_frame_renders_fast_enough_to_play() {
    let g = game_at(6, 60.0);
    let cache = SceneCache::new(&g.map, &g.pads);
    let cam = overview(960, 540);
    let mut cv = Canvas::new(960, 540);
    let t0 = std::time::Instant::now();
    for _ in 0..5 {
        scene::render_world(&mut cv, &cache, &g, &cam, &ViewOpts { hide: None, time: g.time, gun: None }, &[]);
    }
    let ms = t0.elapsed().as_secs_f32() * 200.0;
    // generous bound (CI machines, debug builds): the release figure is ~6 ms
    assert!(ms < if cfg!(debug_assertions) { 2000.0 } else { 60.0 }, "{ms:.1} ms per frame");
}
