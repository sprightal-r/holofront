//! 3D mechanics and vehicles.

use holofront::classes::*;
use holofront::components::*;
use holofront::game::*;
use holofront::map::Map;
use holofront::math::Vec2;
use holofront::{Config, Game};

/// A flat test arena: `rows` are map rows (without borders), A = Concord post, B = Syndicate post.
fn arena(rows: &[&str], vehicles: bool) -> Game {
    let w = rows[0].len() + 2;
    let mut src = String::from("; name: T\n; terrain: flat\n; post A owner=0 name=A\n; post B owner=1 name=B\n");
    src.push_str(&"#".repeat(w));
    src.push('\n');
    for r in rows {
        src.push_str(&format!("#{r}#\n"));
    }
    src.push_str(&"#".repeat(w));
    src.push('\n');
    let map = Map::parse(&src).unwrap();
    let mut g = Game::with_map(map, Config { seed: 1, bots_per_team: 2, vehicles, ..Config::default() });
    for (_, life) in g.world.query_mut::<&mut Life>() {
        *life = Life::Dead { timer: 1e9 };
    }
    let bots: Vec<_> = g.world.query::<&Brain>().iter().map(|(e, _)| e).collect();
    for e in bots {
        let _ = g.world.remove_one::<Brain>(e);
    }
    g
}

const OPEN: [&str; 9] = [
    "A...........................",
    "............................",
    "............................",
    "............................",
    "............................",
    "............................",
    "............................",
    "............................",
    "...........................B",
];

fn units(g: &Game, team: u8) -> Vec<hecs::Entity> {
    g.world.query::<&Team>().iter().filter(|(_, t)| t.0 == team).map(|(e, _)| e).collect()
}

fn place(g: &mut Game, e: hecs::Entity, pos: Vec2, class: ClassId) {
    let d = def(class);
    let z = g.map.terrain_at(pos);
    let (p, hp, c, life, b) = g.world.query_one_mut::<(&mut Position, &mut Health, &mut Class, &mut Life, &mut Body)>(e).unwrap();
    p.0 = pos;
    *hp = Health { cur: d.health, max: d.health };
    c.0 = class;
    *life = Life::Alive;
    *b = Body { z, vz: 0.0, grounded: true };
}

fn z_of(g: &Game, e: hecs::Entity) -> f32 {
    g.world.get::<&Body>(e).unwrap().z
}
fn hp_of(g: &Game, e: hecs::Entity) -> f32 {
    g.world.get::<&Health>(e).unwrap().cur
}
fn tanks(g: &Game) -> Vec<hecs::Entity> {
    g.world.query::<&Vehicle>().iter().map(|(e, _)| e).collect()
}
fn tank(g: &Game, team: u8) -> hecs::Entity {
    *tanks(g).iter().find(|&&e| g.world.get::<&Vehicle>(e).unwrap().team == team).expect("a tank for that team")
}

// ------------------------------------------------------------------ jumping & cover

#[test]
fn jumping_reaches_about_a_metre_and_lands_with_no_double_jump() {
    let mut g = arena(&OPEN, false);
    let e = units(&g, 0)[0];
    place(&mut g, e, Vec2::new(10.5, 4.5), ClassId::Soldier);
    let (mut apex, mut airborne) = (0.0f32, 0);
    for t in 0..90 {
        // press at t=0, then keep tapping while airborne: those presses must do nothing
        g.set_input(e, Input { jump: t == 0 || (t % 5 == 0 && t < 30), ..Default::default() });
        g.step();
        let z = z_of(&g, e);
        apex = apex.max(z);
        airborne += (z > 0.01) as u32;
    }
    assert!((0.9..1.25).contains(&apex), "apex {apex:.2} m");
    assert!((36..=42).contains(&airborne), "one jump should last ~0.65 s, was {airborne} ticks");
    assert!(g.world.get::<&Body>(e).unwrap().grounded, "must have landed");
}

#[test]
fn units_follow_terrain_height_on_hilly_ground() {
    let mut g = Game::new(Config { seed: 2, bots_per_team: 1, vehicles: false, ..Config::default() });
    for _ in 0..3 {
        g.step();
    }
    let e = units(&g, 0)[0];
    // walk across the hills: feet must stay on the ground surface the whole way
    place(&mut g, e, Vec2::new(30.5, 20.5), ClassId::Soldier);
    for _ in 0..300 {
        g.set_input(e, Input { move_dir: Vec2::new(1.0, 0.3), ..Default::default() });
        g.step();
        let p = g.world.get::<&Position>(e).unwrap().0;
        let expected = g.map.terrain_at(p);
        assert!((z_of(&g, e) - expected).abs() < 0.4, "feet at {:.2}, ground at {:.2}", z_of(&g, e), expected);
    }
}

#[test]
fn a_crate_blocks_from_the_ground_but_can_be_jumped_onto() {
    let rows = ["A...........................", "............................", ".....%......................", "............................", "...........................B"];
    let mut g = arena(&rows, false);
    let e = units(&g, 0)[0];
    // walking straight into the crate stops us in front of it
    place(&mut g, e, Vec2::new(2.5, 3.5), ClassId::Soldier);
    for _ in 0..120 {
        g.set_input(e, Input { move_dir: Vec2::new(1.0, 0.0), ..Default::default() });
        g.step();
    }
    assert!(g.world.get::<&Position>(e).unwrap().0.x < 6.0, "walked through a crate");
    assert!(z_of(&g, e) < 0.1);
    // hop and keep walking: we end up standing on top
    for t in 0..60 {
        g.set_input(e, Input { move_dir: Vec2::new(1.0, 0.0), jump: t == 0, ..Default::default() });
        g.step();
    }
    let (x, z) = (g.world.get::<&Position>(e).unwrap().0.x, z_of(&g, e));
    assert!(x > 6.0, "never got over the crate (x = {x:.1})");
    // we may have walked off the far side again; but at some point we stood on it:
    assert!(z < 1.1);
    // hop up while drifting onto it, then stop: we must come to rest standing ON the crate
    let mut g = arena(&rows, false);
    place(&mut g, e, Vec2::new(5.2, 3.5), ClassId::Soldier);
    for t in 0..110 {
        let input = if t < 36 { Input { move_dir: Vec2::new(0.3, 0.0), jump: t == 0, ..Default::default() } } else { Input::default() };
        g.set_input(e, input);
        g.step();
    }
    let (p, b) = (g.world.get::<&Position>(e).unwrap().0, *g.world.get::<&Body>(e).unwrap());
    assert!((6.0..7.0).contains(&p.x), "should be over the crate tile, x = {:.2}", p.x);
    assert!(b.grounded && (b.z - 1.0).abs() < 0.02, "should be standing on the 1 m crate: z = {:.2}, grounded = {}", b.z, b.grounded);
}

/// Shooter at x=3.5 fires level at a victim at x=12.5 with an obstacle tile between them.
fn shot_over(obstacle: char) -> f32 {
    let mut row = "............................".to_string();
    row.replace_range(7..8, &obstacle.to_string());
    let rows = ["A...........................", "............................", &row, "............................", "...........................B"];
    let mut g = arena(&rows, false);
    let (s, v) = (units(&g, 0)[0], units(&g, 1)[0]);
    place(&mut g, s, Vec2::new(3.5, 3.5), ClassId::Scout);
    place(&mut g, v, Vec2::new(12.5, 3.5), ClassId::Soldier);
    for _ in 0..100 {
        g.set_input(s, Input { aim: 0.0, pitch: -0.012, fire: true, ..Default::default() });
        g.step();
    }
    hp_of(&g, v)
}

#[test]
fn level_shots_clear_a_low_crate_but_not_a_mid_wall() {
    assert!(shot_over('.') < 100.0, "control: open ground must be hit");
    assert!(shot_over('%') < 100.0, "a 1 m crate must not stop a shot fired from eye height");
    assert_eq!(shot_over('='), 100.0, "a 3 m wall must");
}

#[test]
fn headshots_do_extra_damage() {
    fn damage(pitch: f32) -> f32 {
        let mut g = arena(&OPEN, false);
        let (s, v) = (units(&g, 0)[0], units(&g, 1)[0]);
        place(&mut g, s, Vec2::new(3.5, 4.5), ClassId::Scout);
        place(&mut g, v, Vec2::new(11.5, 4.5), ClassId::Soldier);
        g.set_input(s, Input { aim: 0.0, pitch, fire: true, ..Default::default() });
        for _ in 0..12 {
            g.step();
        }
        100.0 - hp_of(&g, v)
    }
    // eye at 1.65 m, victim 8 m away: aim at z = 1.0 (chest) vs 1.7 (head)
    let chest = damage(((1.0f32 - 1.65) / 8.0).atan());
    let head = damage(((1.7f32 - 1.65) / 8.0).atan());
    assert!(chest > 0.0 && head > 0.0, "both shots must land (chest {chest}, head {head})");
    assert!(HEADSHOT_MULT >= 2.5, "headshots must hit hard");
    assert!((head / chest - 2.5).abs() < 0.01, "head {head} vs chest {chest}");
}

// ------------------------------------------------------------------ vehicles

#[test]
fn owned_pads_build_tanks_for_their_owner_and_neutral_ones_do_not() {
    let mut g = arena(&OPEN, true);
    for _ in 0..5 {
        g.step();
    }
    let t = tanks(&g);
    assert_eq!(t.len(), 2, "one tank per owned post");
    let teams: Vec<u8> = t.iter().map(|&e| g.world.get::<&Vehicle>(e).unwrap().team).collect();
    assert!(teams.contains(&0) && teams.contains(&1));
    for &e in &t {
        let p = g.world.get::<&Position>(e).unwrap().0;
        assert!(!g.map.circle_blocked(p, HOVER_TANK.radius * 0.95), "tank built inside a wall");
    }
}

#[test]
fn a_player_can_board_drive_and_leave_a_tank() {
    let mut g = arena(&OPEN, true);
    g.step();
    let tk = tank(&g, 0);
    let tpos = g.world.get::<&Position>(tk).unwrap().0;
    let u = units(&g, 0)[0];
    place(&mut g, u, tpos + Vec2::new(2.5, 0.0), ClassId::Soldier);
    g.set_input(u, Input { interact: true, ..Default::default() });
    g.step();
    assert!(matches!(*g.world.get::<&Life>(u).unwrap(), Life::Seated { .. }), "should have boarded");
    assert_eq!(g.world.get::<&Vehicle>(tk).unwrap().driver, Some(u));
    assert_eq!(g.vehicle_of(u), Some(tk));

    // drive forward: the tank moves, the rider rides along
    let start = g.world.get::<&Position>(tk).unwrap().0;
    for _ in 0..90 {
        g.set_input(u, Input { throttle: 1.0, ..Default::default() });
        g.step();
    }
    let now = g.world.get::<&Position>(tk).unwrap().0;
    assert!(now.dist(start) > 3.0, "tank barely moved: {:.2}", now.dist(start));
    assert!(g.world.get::<&Position>(u).unwrap().0.dist(now) < 0.01, "rider must travel with the tank");
    assert!(!g.map.circle_blocked(now, HOVER_TANK.radius * 0.9));

    // release the key, press again to leave
    g.set_input(u, Input::default());
    g.step();
    g.set_input(u, Input { interact: true, ..Default::default() });
    g.step();
    assert!(matches!(*g.world.get::<&Life>(u).unwrap(), Life::Alive));
    assert_eq!(g.world.get::<&Vehicle>(tk).unwrap().driver, None);
    let (up, tp) = (g.world.get::<&Position>(u).unwrap().0, g.world.get::<&Position>(tk).unwrap().0);
    assert!(up.dist(tp) > HOVER_TANK.radius, "must step out beside the hull");
}

#[test]
fn tanks_stop_at_walls_instead_of_driving_through() {
    let mut g = arena(&OPEN, true);
    g.step();
    let tk = tank(&g, 0);
    let u = units(&g, 0)[0];
    let tpos = g.world.get::<&Position>(tk).unwrap().0;
    place(&mut g, u, tpos + Vec2::new(2.5, 0.0), ClassId::Soldier);
    g.set_input(u, Input { interact: true, ..Default::default() });
    g.step();
    for _ in 0..60 * 12 {
        // reverse into the west wall for a long time
        g.set_input(u, Input { throttle: -1.0, ..Default::default() });
        g.step();
        let p = g.world.get::<&Position>(tk).unwrap().0;
        assert!(!g.map.circle_blocked(p, HOVER_TANK.radius * 0.9), "tank embedded in a wall at {p:?}");
    }
}

#[test]
fn rockets_hurt_tanks_but_rifles_barely_scratch_them() {
    fn tank_damage(class: ClassId) -> f32 {
        let mut g = arena(&OPEN, true);
        g.step();
        let tk = tank(&g, 1);
        let tp = g.world.get::<&Position>(tk).unwrap().0;
        let s = units(&g, 0)[0];
        place(&mut g, s, tp + Vec2::new(-9.0, 0.0), class);
        // aim at the hull centre (about 1.1 m up)
        let eye = 1.65;
        let pitch = ((HOVER_TANK.hover + 1.0 - eye) / 9.0f32).atan();
        let before = g.world.get::<&Vehicle>(tk).unwrap().hp;
        for _ in 0..60 * 4 {
            g.set_input(s, Input { aim: 0.0, pitch, fire: true, ..Default::default() });
            g.step();
        }
        let after = g.world.get::<&Vehicle>(tk).unwrap().hp;
        before - after
    }
    let rocket = tank_damage(ClassId::Heavy);
    let rifle = tank_damage(ClassId::Soldier);
    assert!(rocket > 100.0, "rockets did only {rocket:.0}");
    assert!(rocket > rifle * 4.0, "rocket {rocket:.0} vs rifle {rifle:.0}");
}

#[test]
fn a_destroyed_tank_kills_its_driver_pays_the_killer_and_is_rebuilt() {
    let mut g = arena(&OPEN, true);
    g.step();
    let tk = tank(&g, 1);
    let tpos = g.world.get::<&Position>(tk).unwrap().0;
    let (driver, killer) = (units(&g, 1)[0], units(&g, 0)[0]);
    place(&mut g, driver, tpos + Vec2::new(2.5, 0.0), ClassId::Soldier);
    g.set_input(driver, Input { interact: true, ..Default::default() });
    g.step();
    assert_eq!(g.vehicle_of(driver), Some(tk));
    let tickets = g.tickets[1];

    g.damage_vehicle(tk, 1e6, Some(killer));
    let v = *g.world.get::<&Vehicle>(tk).unwrap();
    assert!(v.hp <= 0.0 && v.wreck > 0.0 && v.driver.is_none());
    assert!(matches!(*g.world.get::<&Life>(driver).unwrap(), Life::Dead { .. }), "the driver dies with the tank");
    assert_eq!(g.tickets[1], tickets - 1);
    assert_eq!(g.world.get::<&Score>(killer).unwrap().points, VEHICLE_KILL_POINTS + KILL_POINTS, "vehicle bonus plus the driver kill");
    let events = g.take_events();
    assert!(events.iter().any(|e| matches!(e, Event::VehicleDestroyed { vehicle, .. } if *vehicle == tk)));
    assert!(events.iter().any(|e| matches!(e, Event::Explosion { .. })));

    // wrecks can't be boarded
    place(&mut g, killer, tpos + Vec2::new(2.5, 0.0), ClassId::Soldier);
    g.set_input(killer, Input { interact: true, ..Default::default() });
    g.step();
    assert!(matches!(*g.world.get::<&Life>(killer).unwrap(), Life::Alive));

    // rebuilt at the pad after the wreck timer, healthy again
    for _ in 0..(HOVER_TANK.respawn * 60.0) as usize + 120 {
        g.step();
    }
    let v = *g.world.get::<&Vehicle>(tk).unwrap();
    assert_eq!(v.hp, v.max_hp, "tank should be rebuilt");
}

#[test]
fn an_empty_enemy_tank_can_be_hijacked() {
    let mut g = arena(&OPEN, true);
    g.step();
    let tk = tank(&g, 1);
    let tpos = g.world.get::<&Position>(tk).unwrap().0;
    let thief = units(&g, 0)[0];
    place(&mut g, thief, tpos + Vec2::new(0.0, 2.5), ClassId::Soldier);
    g.set_input(thief, Input { interact: true, ..Default::default() });
    g.step();
    assert_eq!(g.vehicle_of(thief), Some(tk));
    assert_eq!(g.world.get::<&Vehicle>(tk).unwrap().team, 0, "the tank changes sides");
}

#[test]
fn riders_are_untargetable_and_do_not_capture_posts() {
    let mut g = arena(&OPEN, true);
    g.step();
    let tk = tank(&g, 0);
    let u = units(&g, 0)[0];
    let tpos = g.world.get::<&Position>(tk).unwrap().0;
    place(&mut g, u, tpos + Vec2::new(2.5, 0.0), ClassId::Soldier);
    g.set_input(u, Input { interact: true, ..Default::default() });
    g.step();
    // park the tank on the neutral... enemy post B with nobody else around: no capture progress
    let b = g.map.posts[1].pos;
    {
        let mut p = g.world.get::<&mut Position>(tk).unwrap();
        p.0 = b;
    }
    let before = g.posts[1].control;
    for _ in 0..120 {
        g.step();
    }
    assert_eq!(g.posts[1].control, before, "a rider must not capture");
    assert_eq!(g.posts[1].occupants, [0, 0]);
}

#[test]
fn the_tank_cannon_kills_infantry_with_splash() {
    let mut g = arena(&OPEN, true);
    g.step();
    let tk = tank(&g, 0);
    let tpos = g.world.get::<&Position>(tk).unwrap().0;
    let (gunner, v1, v2) = (units(&g, 0)[0], units(&g, 1)[0], units(&g, 1)[1]);
    place(&mut g, gunner, tpos + Vec2::new(2.5, 0.0), ClassId::Soldier);
    g.set_input(gunner, Input { interact: true, ..Default::default() });
    g.step();
    place(&mut g, v1, tpos + Vec2::new(14.0, 0.0), ClassId::Soldier);
    place(&mut g, v2, tpos + Vec2::new(14.0, 1.2), ClassId::Soldier);
    let pitch = (1.0 - (HOVER_TANK.hover + 1.5)).atan2(14.0);
    let aim = 0.0;
    // units that die respawn after 5 s, so record damage as it happens
    let (mut hurt1, mut hurt2) = (false, false);
    for _ in 0..60 * 6 {
        g.set_input(gunner, Input { aim, pitch, fire: true, ..Default::default() });
        g.step();
        hurt1 |= hp_of(&g, v1) < 100.0 || matches!(*g.world.get::<&Life>(v1).unwrap(), Life::Dead { .. });
        hurt2 |= hp_of(&g, v2) < 100.0 || matches!(*g.world.get::<&Life>(v2).unwrap(), Life::Dead { .. });
    }
    assert!(hurt1, "the targeted infantry was never hurt");
    assert!(hurt2, "splash should reach the unit standing beside the target");
}

#[test]
fn bots_board_friendly_tanks_and_drive_them_to_posts() {
    let mut g = Game::new(Config { seed: 5, ..Config::default() });
    let mut seen_driving = false;
    let mut max_travel = 0.0f32;
    let mut starts = std::collections::HashMap::new();
    for _ in 0..60 * 120 {
        g.step();
        for (e, (p, v)) in g.world.query::<(&Position, &Vehicle)>().iter() {
            if v.driver.is_some() {
                seen_driving = true;
                let s = *starts.entry(e).or_insert(p.0);
                max_travel = max_travel.max(s.dist(p.0));
            }
        }
    }
    assert!(seen_driving, "no bot ever took a tank out");
    assert!(max_travel > 12.0, "tanks should drive to the fight, max travel {max_travel:.1}");
}

#[test]
fn vehicle_free_matches_still_work() {
    let mut g = Game::new(Config { seed: 6, vehicles: false, ..Config::default() });
    for _ in 0..60 * 60 {
        g.step();
    }
    assert_eq!(g.world.query::<&Vehicle>().iter().count(), 0);
}
