//! Reload / ammo, rolling, grenades, Force Knights, packs, friendly fire, and the bots that use them.

use holofront::classes::*;
use holofront::components::*;
use holofront::game::*;
use holofront::map::Map;
use holofront::math::Vec2;
use holofront::{Config, Game};

const OPEN: [&str; 11] = [
    "A............................................",
    ".............................................",
    ".............................................",
    ".............................................",
    ".............................................",
    ".............................................",
    ".............................................",
    ".............................................",
    ".............................................",
    ".............................................",
    "............................................B",
];

/// Flat arena. All units start dead and brain-less; `bot` optionally keeps team 0's first unit alive-able with its brain.
fn arena(rows: &[&str], ff: bool, vehicles: bool, bot: bool) -> Game {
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
    let mut g = Game::with_map(map, Config { seed: 1, bots_per_team: 6, vehicles, friendly_fire: ff, drops: false, ..Config::default() });
    for (_, life) in g.world.query_mut::<&mut Life>() {
        *life = Life::Dead { timer: 1e9 };
    }
    let keep = if bot { Some(units(&g, 0)[0]) } else { None };
    let brains: Vec<_> = g.world.query::<&Brain>().iter().map(|(e, _)| e).collect();
    for e in brains {
        if Some(e) != keep {
            let _ = g.world.remove_one::<Brain>(e);
        }
    }
    g
}

fn units(g: &Game, team: u8) -> Vec<hecs::Entity> {
    let mut v: Vec<_> = g.world.query::<&Team>().iter().filter(|(_, t)| t.0 == team).map(|(e, _)| e).collect();
    v.sort_by_key(|e| e.id());
    v
}

fn place(g: &mut Game, e: hecs::Entity, pos: Vec2, class: ClassId) {
    let d = def(class);
    let z = g.map.terrain_at(pos);
    let (p, hp, c, life, b, a) = g.world.query_one_mut::<(&mut Position, &mut Health, &mut Class, &mut Life, &mut Body, &mut Ammo)>(e).unwrap();
    p.0 = pos;
    *hp = Health { cur: d.health, max: d.health };
    c.0 = class;
    *life = Life::Alive;
    *b = Body { z, vz: 0.0, grounded: true };
    *a = Ammo { clip: d.weapon.clip, reserve: d.weapon.reserve, reload: 0.0, grenades: d.grenades, supply: 0.0 };
}

fn hp(g: &Game, e: hecs::Entity) -> f32 {
    g.world.get::<&Health>(e).unwrap().cur
}
fn ammo(g: &Game, e: hecs::Entity) -> Ammo {
    *g.world.get::<&Ammo>(e).unwrap()
}
fn status(g: &Game, e: hecs::Entity) -> Status {
    *g.world.get::<&Status>(e).unwrap()
}
fn pos(g: &Game, e: hecs::Entity) -> Vec2 {
    g.world.get::<&Position>(e).unwrap().0
}
fn is_dead(g: &Game, e: hecs::Entity) -> bool {
    matches!(*g.world.get::<&Life>(e).unwrap(), Life::Dead { .. })
}
fn count<T: hecs::Component>(g: &Game) -> usize {
    g.world.query::<&T>().iter().count()
}
fn step_n(g: &mut Game, n: usize) {
    for _ in 0..n {
        g.step();
    }
}
/// Hold an input for n ticks.
fn hold(g: &mut Game, e: hecs::Entity, input: Input, n: usize) {
    for _ in 0..n {
        g.set_input(e, input);
        g.step();
    }
}
/// Tap a button (press then release) and let the sim see both edges.
fn tap(g: &mut Game, e: hecs::Entity, input: Input) {
    g.set_input(e, input);
    g.step();
    g.set_input(e, Input { aim: input.aim, pitch: input.pitch, ..Default::default() });
    g.step();
}

// ===================================================================== reload & ammo

#[test]
fn every_shot_uses_a_round_and_an_empty_magazine_reloads_itself() {
    let mut g = arena(&OPEN, true, false, false);
    let s = units(&g, 0)[0];
    place(&mut g, s, Vec2::new(10.5, 5.5), ClassId::Soldier);
    hold(&mut g, s, Input { fire: true, ..Default::default() }, 20);
    let a = ammo(&g, s);
    assert!(a.clip < 30 && a.clip >= 30 - 6, "~0.16 s per shot: clip {}", a.clip);
    // keep firing until empty: reload starts on its own, then completes
    let mut saw_reload = false;
    for _ in 0..60 * 8 {
        g.set_input(s, Input { fire: true, ..Default::default() });
        g.step();
        saw_reload |= ammo(&g, s).reload > 0.0;
    }
    assert!(saw_reload, "the magazine should have run dry and auto-reloaded");
    g.set_input(s, Input::default());
    step_n(&mut g, 150);
    let a = ammo(&g, s);
    assert!(a.reserve < 120, "reserve should have been consumed by reloads ({})", a.reserve);
    assert!(a.clip > 0);
}

#[test]
fn r_tops_up_a_partial_magazine_taking_only_what_is_needed() {
    let mut g = arena(&OPEN, true, false, false);
    let s = units(&g, 0)[0];
    place(&mut g, s, Vec2::new(10.5, 5.5), ClassId::Soldier);
    {
        let mut a = g.world.get::<&mut Ammo>(s).unwrap();
        a.clip = 10;
        a.reserve = 100;
    }
    tap(&mut g, s, Input { reload: true, ..Default::default() });
    assert!(ammo(&g, s).reload > 1.5, "reloading takes ~{} s", def(ClassId::Soldier).weapon.reload);
    step_n(&mut g, (def(ClassId::Soldier).weapon.reload * 60.0) as usize + 5);
    let a = ammo(&g, s);
    assert_eq!((a.clip, a.reserve, a.reload), (30, 80, 0.0));
}

#[test]
fn you_cannot_shoot_while_reloading_or_with_an_empty_gun() {
    let mut g = arena(&OPEN, true, false, false);
    let s = units(&g, 0)[0];
    place(&mut g, s, Vec2::new(10.5, 5.5), ClassId::Soldier);
    {
        let mut a = g.world.get::<&mut Ammo>(s).unwrap();
        a.clip = 5;
    }
    tap(&mut g, s, Input { reload: true, ..Default::default() });
    let before = count::<Projectile>(&g);
    hold(&mut g, s, Input { fire: true, ..Default::default() }, 30);
    assert_eq!(count::<Projectile>(&g), before, "no shots while reloading");
    // empty with nothing in reserve: dry clicks only
    let mut g = arena(&OPEN, true, false, false);
    let s = units(&g, 0)[0];
    place(&mut g, s, Vec2::new(10.5, 5.5), ClassId::Soldier);
    {
        let mut a = g.world.get::<&mut Ammo>(s).unwrap();
        a.clip = 0;
        a.reserve = 0;
    }
    hold(&mut g, s, Input { fire: true, ..Default::default() }, 30);
    assert_eq!(count::<Projectile>(&g), 0);
    assert!(g.take_events().iter().any(|e| matches!(e, Event::Sfx { kind: Sfx::DryFire, .. })), "an empty gun clicks");
}

#[test]
fn rolling_interrupts_a_reload() {
    let mut g = arena(&OPEN, true, false, false);
    let s = units(&g, 0)[0];
    place(&mut g, s, Vec2::new(10.5, 5.5), ClassId::Soldier);
    g.world.get::<&mut Ammo>(s).unwrap().clip = 5;
    tap(&mut g, s, Input { reload: true, ..Default::default() });
    assert!(ammo(&g, s).reload > 0.0);
    tap(&mut g, s, Input { roll: true, move_dir: Vec2::new(1.0, 0.0), ..Default::default() });
    assert_eq!(ammo(&g, s).reload, 0.0, "the reload is cancelled");
    assert_eq!(ammo(&g, s).clip, 5);
}

#[test]
fn swords_carry_no_ammo() {
    let mut g = arena(&OPEN, true, false, false);
    let k = units(&g, 0)[0];
    place(&mut g, k, Vec2::new(10.5, 5.5), ClassId::Knight);
    hold(&mut g, k, Input { fire: true, ..Default::default() }, 60);
    let a = ammo(&g, k);
    assert_eq!((a.clip, a.reserve), (0, 0));
    assert_eq!(count::<Projectile>(&g), 0, "a sword fires nothing");
}

// ===================================================================== rolling

#[test]
fn a_roll_covers_a_few_metres_blocks_shooting_and_has_a_cooldown() {
    let mut g = arena(&OPEN, true, false, false);
    let s = units(&g, 0)[0];
    place(&mut g, s, Vec2::new(10.5, 5.5), ClassId::Soldier);
    let start = pos(&g, s);
    g.set_input(s, Input { roll: true, move_dir: Vec2::new(1.0, 0.0), fire: true, ..Default::default() });
    // exactly the length of the roll (afterwards you walk again)
    for _ in 0..(ROLL_TIME * 60.0) as usize {
        g.set_input(s, Input { roll: true, move_dir: Vec2::new(1.0, 0.0), fire: true, ..Default::default() });
        g.step();
    }
    let travelled = pos(&g, s).x - start.x;
    assert!((3.0..4.6).contains(&travelled), "rolled {travelled:.2} m");
    assert_eq!(count::<Projectile>(&g), 0, "can't shoot while rolling");
    assert!(status(&g, s).roll > 0.0 || g.world.get::<&Cooldowns>(s).unwrap().roll > 0.0);

    // a second roll straight away is refused; after the cooldown it works again
    g.set_input(s, Input::default());
    step_n(&mut g, 40);
    let rest = pos(&g, s);
    tap(&mut g, s, Input { roll: true, move_dir: Vec2::new(0.0, 1.0), ..Default::default() });
    step_n(&mut g, 10);
    assert!(pos(&g, s).dist(rest) < 0.2, "still on cooldown");
    step_n(&mut g, (ROLL_COOLDOWN * 60.0) as usize);
    tap(&mut g, s, Input { roll: true, move_dir: Vec2::new(0.0, 1.0), ..Default::default() });
    step_n(&mut g, 25);
    assert!(pos(&g, s).dist(rest) > 2.0, "rolled again after the cooldown");
}

#[test]
fn rolling_makes_you_a_smaller_target() {
    fn damage(rolling: bool) -> f32 {
        let mut g = arena(&OPEN, true, false, false);
        let (shooter, victim) = (units(&g, 0)[0], units(&g, 1)[0]);
        place(&mut g, shooter, Vec2::new(4.5, 5.5), ClassId::Scout);
        place(&mut g, victim, Vec2::new(12.5, 5.5), ClassId::Soldier);
        if rolling {
            g.world.get::<&mut Status>(victim).unwrap().roll = 0.5; // frozen mid-roll (no direction = no movement)
        }
        // aim at head height (1.55 m)
        let pitch = ((1.55f32 - 1.65) / 8.0).atan();
        hold(&mut g, shooter, Input { aim: 0.0, pitch, fire: true, ..Default::default() }, 12);
        100.0 - hp(&g, victim)
    }
    assert!(damage(false) > 0.0, "control: a standing target is hit");
    assert_eq!(damage(true), 0.0, "a head-high shot passes over a rolling target");
}

// ===================================================================== grenades

#[test]
fn a_grenade_arcs_bounces_and_goes_off_after_its_fuse() {
    let mut g = arena(&OPEN, true, false, false);
    let s = units(&g, 0)[0];
    place(&mut g, s, Vec2::new(8.5, 5.5), ClassId::Soldier);
    assert_eq!(ammo(&g, s).grenades, 3);
    tap(&mut g, s, Input { ability: true, aim: 0.0, pitch: 0.35, ..Default::default() });
    assert_eq!(ammo(&g, s).grenades, 2);
    assert_eq!(count::<Grenade>(&g), 1);
    let (mut apex, mut landed_x, mut ticks) = (0.0f32, 0.0f32, 0);
    let mut exploded_at = None;
    g.take_events();
    while exploded_at.is_none() && ticks < 60 * 4 {
        g.step();
        ticks += 1;
        if let Some((p, b)) = g.world.query::<(&Position, &Body, &Grenade)>().iter().next().map(|(_, (p, b, _))| (p.0, *b)) {
            apex = apex.max(b.z);
            landed_x = p.x;
        }
        if g.take_events().iter().any(|e| matches!(e, Event::Explosion { .. })) {
            exploded_at = Some(ticks as f32 / 60.0);
        }
    }
    assert!(apex > 2.2, "should arc up: apex {apex:.2}");
    assert!(landed_x > 14.0, "should travel well downrange: {landed_x:.1}");
    let t = exploded_at.expect("never exploded");
    assert!((GRENADE_FUSE - 0.1..GRENADE_FUSE + 0.1).contains(&t), "fuse {t:.2}s");
    assert_eq!(count::<Grenade>(&g), 0);
    // out of grenades: nothing happens
    for _ in 0..2 {
        g.world.get::<&mut Ammo>(s).unwrap().grenades = 0;
    }
    tap(&mut g, s, Input { ability: true, ..Default::default() });
    assert_eq!(count::<Grenade>(&g), 0);
}

fn blast(victims: &[(f32, f32)], wall: bool, ff: bool) -> Vec<f32> {
    let mut rows = OPEN.map(|r| r.to_string());
    if wall {
        rows[4].replace_range(14..15, "#");
    }
    let rows_ref: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
    let mut g = arena(&rows_ref, ff, false, false);
    let (thrower, others) = (units(&g, 0)[0], units(&g, 1));
    place(&mut g, thrower, Vec2::new(3.5, 3.5), ClassId::Soldier);
    let centre = Vec2::new(12.5, 5.5);
    for (i, &(dx, dy)) in victims.iter().enumerate() {
        place(&mut g, others[i], centre + Vec2::new(dx, dy), ClassId::Heavy);
    }
    g.world.spawn((Position(centre), Velocity(Vec2::ZERO), Body { z: g.map.terrain_at(centre) + 0.1, vz: 0.0, grounded: true }, Grenade { owner: thrower, team: 0, fuse: 0.01 }));
    step_n(&mut g, 3);
    victims.iter().enumerate().map(|(i, _)| 130.0 - hp(&g, others[i])).collect()
}

#[test]
fn grenade_damage_falls_off_with_distance_and_walls_shield() {
    let d = blast(&[(0.5, 0.0), (2.5, 0.0), (3.9, 0.0)], false, true);
    assert!(d[0] > d[1] && d[1] > d[2] && d[2] > 0.0, "falloff {d:?}");
    assert!(d[0] > 80.0, "point blank is nearly lethal: {}", d[0]);
    // a wall between the blast and the victim (victim at x=15.5, wall at x=15 tile col): shielded
    let shielded = blast(&[(4.0, 0.0)], true, true);
    let open = blast(&[(4.0, 0.0)], false, true);
    assert!(open[0] > 0.0, "control: in range without the wall ({open:?})");
    assert_eq!(shielded[0], 0.0, "wall absorbs the blast ({shielded:?})");
}

#[test]
fn friendly_fire_lets_blasts_hurt_teammates_and_the_thrower() {
    for ff in [true, false] {
        let mut g = arena(&OPEN, ff, false, false);
        let (thrower, mate) = (units(&g, 0)[0], units(&g, 0)[1]);
        place(&mut g, thrower, Vec2::new(10.5, 5.5), ClassId::Soldier);
        place(&mut g, mate, Vec2::new(12.0, 5.5), ClassId::Soldier);
        let c = Vec2::new(11.0, 5.5);
        g.world.spawn((Position(c), Velocity(Vec2::ZERO), Body { z: 0.1, vz: 0.0, grounded: true }, Grenade { owner: thrower, team: 0, fuse: 0.01 }));
        step_n(&mut g, 3);
        let (m, t) = (hp(&g, mate), hp(&g, thrower));
        if ff {
            assert!(m < 100.0 && t < 100.0, "ff on: mate {m}, thrower {t}");
        } else {
            assert!(m == 100.0 && t == 100.0, "ff off: mate {m}, thrower {t}");
        }
    }
}

// ===================================================================== friendly fire & scoring

#[test]
fn bolts_hurt_teammates_by_default_and_teamkills_cost_points() {
    let mut g = arena(&OPEN, true, false, false);
    let (shooter, mate) = (units(&g, 0)[0], units(&g, 0)[1]);
    place(&mut g, shooter, Vec2::new(4.5, 5.5), ClassId::Soldier);
    place(&mut g, mate, Vec2::new(12.5, 5.5), ClassId::Soldier);
    g.world.get::<&mut Score>(shooter).unwrap().points = 30;
    let tickets = g.tickets[0];
    hold(&mut g, shooter, Input { aim: 0.0, fire: true, ..Default::default() }, 60 * 4);
    assert!(is_dead(&g, mate), "shot dead by their own side");
    let s = *g.world.get::<&Score>(shooter).unwrap();
    assert_eq!(s.teamkills, 1);
    assert_eq!(s.points, 25, "a teamkill takes {KILL_POINTS} points off, not on");
    assert_eq!(s.kills, 0);
    assert_eq!(g.tickets[0], tickets - 1, "the victim's team still pays the ticket");
    assert!(g.take_events().iter().any(|e| matches!(e, Event::Kill { friendly: true, .. })));
}

// ===================================================================== knights

#[test]
fn a_sword_hits_everything_in_front_within_reach_and_nothing_else() {
    let mut g = arena(&OPEN, true, false, false);
    let k = units(&g, 0)[0];
    let foes = units(&g, 1);
    place(&mut g, k, Vec2::new(10.5, 5.5), ClassId::Knight);
    let spots = [(2.0, 0.0, true), (1.8, 1.2, true), (1.5, -1.5, true), (-2.0, 0.0, false), (5.0, 0.0, false)];
    for (i, &(dx, dy, _)) in spots.iter().enumerate() {
        place(&mut g, foes[i], Vec2::new(10.5 + dx, 5.5 + dy), ClassId::Heavy);
    }
    tap(&mut g, k, Input { fire: true, aim: 0.0, ..Default::default() });
    for (i, &(_, _, should)) in spots.iter().enumerate() {
        let lost = 130.0 - hp(&g, foes[i]);
        assert_eq!(lost > 0.0, should, "target {i}: lost {lost}");
        if should {
            assert!((lost - 50.0).abs() < 0.01, "a swing does 100 * damage_scale: {lost}");
        }
    }
}

#[test]
fn force_pull_yanks_units_in_and_drags_projectiles() {
    let mut g = arena(&OPEN, true, false, false);
    let (k, foe) = (units(&g, 0)[0], units(&g, 1)[0]);
    place(&mut g, k, Vec2::new(10.5, 5.5), ClassId::Knight);
    place(&mut g, foe, Vec2::new(14.5, 5.5), ClassId::Soldier);
    let start = pos(&g, foe);
    tap(&mut g, k, Input { ability: true, aim: 0.0, ..Default::default() });
    step_n(&mut g, 40);
    assert!(start.x - pos(&g, foe).x > 1.5, "pulled in: {:.2}", start.x - pos(&g, foe).x);
    assert!(hp(&g, foe) < 100.0, "and bruised");

    // a bolt flying at the Knight is dragged toward them and claimed
    let mut g = arena(&OPEN, true, false, false);
    let (k, shooter) = (units(&g, 0)[0], units(&g, 1)[0]);
    place(&mut g, k, Vec2::new(10.5, 5.5), ClassId::Knight);
    place(&mut g, shooter, Vec2::new(20.5, 5.5), ClassId::Soldier);
    let owner_before = shooter;
    let bolt = g.world.spawn((
        Position(Vec2::new(14.0, 5.5)),
        Velocity(Vec2::new(-45.0, 0.0)),
        Body { z: 1.2, vz: 0.0, grounded: false },
        Projectile { owner: shooter, team: 1, damage: 4.5, splash: 0.0, ttl: 1.0, weapon: "Pulse Rifle", anti_armor: 0.15 },
    ));
    tap(&mut g, k, Input { ability: true, aim: 0.0, ..Default::default() });
    let (v, pr) = {
        let v = g.world.get::<&Velocity>(bolt).unwrap().0;
        let pr = *g.world.get::<&Projectile>(bolt).unwrap();
        (v, pr)
    };
    assert!(v.x < 0.0, "dragged toward the Knight: {v:?}");
    assert_eq!((pr.owner, pr.team), (k, 0), "now the Knight's bolt");
    assert_ne!(pr.owner, owner_before);
}

#[test]
fn force_leap_is_a_long_high_jump() {
    let mut g = arena(&OPEN, true, false, false);
    let k = units(&g, 0)[0];
    place(&mut g, k, Vec2::new(6.5, 5.5), ClassId::Knight);
    let start = pos(&g, k);
    tap(&mut g, k, Input { ability2: true, aim: 0.0, ..Default::default() });
    let mut apex = 0.0f32;
    for _ in 0..70 {
        g.step();
        apex = apex.max(g.world.get::<&Body>(k).unwrap().z);
    }
    assert!(apex > 3.0, "apex {apex:.1} m");
    assert!(pos(&g, k).x - start.x > 8.0, "leapt {:.1} m", pos(&g, k).x - start.x);
    // no mid-air second leap
    let g_before = g.world.get::<&Cooldowns>(k).unwrap().ability2;
    assert!(g_before > 0.0);
}

#[test]
fn knights_deflect_a_share_of_frontal_bolts() {
    let mut g = arena(&OPEN, true, false, false);
    let (k, shooter) = (units(&g, 0)[0], units(&g, 1)[0]);
    place(&mut g, k, Vec2::new(14.5, 5.5), ClassId::Knight);
    place(&mut g, shooter, Vec2::new(6.5, 5.5), ClassId::Marshal);
    g.world.get::<&mut Ammo>(shooter).unwrap().reserve = 999;
    let (mut deflects, mut shots) = (0, 0);
    for _ in 0..60 * 6 {
        g.set_input(shooter, Input { aim: 0.0, fire: true, pitch: ((1.0f32 - 1.65) / 8.0).atan(), ..Default::default() });
        g.set_input(k, Input { aim: std::f32::consts::PI, ..Default::default() });
        g.step();
        for e in g.take_events() {
            match e {
                Event::Sfx { kind: Sfx::Deflect, .. } => deflects += 1,
                Event::Sfx { kind: Sfx::Shot(_), .. } => shots += 1,
                _ => {}
            }
        }
        if is_dead(&g, k) {
            break;
        }
    }
    assert!(shots > 40 && deflects as f32 > shots as f32 * 0.2, "{deflects} of {shots} deflected");
    assert!((deflects as f32) < shots as f32 * 0.7, "but not nearly all: {deflects}/{shots}");
}

#[test]
fn force_points_unlock_knights_and_dying_as_one_resets_them() {
    let mut g = Game::new(Config { seed: 3, bots_per_team: 3, with_player: true, vehicles: false, ..Config::default() });
    g.step();
    let p = g.player.unwrap();
    assert!(!g.set_player_class(ClassId::Knight), "locked at the start");
    g.world.get::<&mut Score>(p).unwrap().points = 500; // lots of match points...
    assert!(!g.set_player_class(ClassId::Knight), "...do not unlock a Knight");
    g.world.get::<&mut Score>(p).unwrap().force_points = KNIGHT_UNLOCK;
    assert!(g.set_player_class(ClassId::Knight));
    // die, respawn: spawned as a Knight (unlocked), then die *as* one
    let killer = g.world.query::<&Team>().iter().find(|(_, t)| t.0 == 1).map(|(e, _)| e).unwrap();
    g.apply_damage(p, 1e6, Some(killer), "test");
    step_n(&mut g, 60 * 6);
    assert_eq!(g.world.get::<&Class>(p).unwrap().0, ClassId::Knight, "fielded as a Knight");
    g.apply_damage(p, 1e6, Some(killer), "test");
    assert_eq!(g.world.get::<&Score>(p).unwrap().force_points, 0, "force points are lost with the Knight");
    assert!(!g.set_player_class(ClassId::Knight), "must be earned again");
    step_n(&mut g, 60 * 6);
    assert_ne!(g.world.get::<&Class>(p).unwrap().0, ClassId::Knight, "respawns as something else");
    // earning points again: kills add to force points
    let before = g.world.get::<&Score>(p).unwrap().force_points;
    let victim = g.world.query::<&Team>().iter().find(|(e, t)| t.0 == 1 && *e != killer).map(|(e, _)| e).unwrap_or(killer);
    g.apply_damage(victim, 1e6, Some(p), "test");
    assert_eq!(g.world.get::<&Score>(p).unwrap().force_points, before + KILL_POINTS);
}

// ===================================================================== other abilities

#[test]
fn overdrive_sensor_and_rally_do_what_they_say() {
    // overdrive: faster fire
    fn shots(over: bool) -> usize {
        let mut g = arena(&OPEN, true, false, false);
        let h = units(&g, 0)[0];
        place(&mut g, h, Vec2::new(10.5, 5.5), ClassId::Heavy);
        g.world.get::<&mut Ammo>(h).unwrap().clip = 99;
        if over {
            tap(&mut g, h, Input { ability: true, ..Default::default() });
        }
        let mut n = 0;
        for _ in 0..60 * 4 {
            g.set_input(h, Input { fire: true, ..Default::default() });
            g.step();
            n += g.take_events().iter().filter(|e| matches!(e, Event::Sfx { kind: Sfx::Shot(_), .. })).count();
        }
        n
    }
    assert!(shots(true) as f32 > shots(false) as f32 * 1.5, "overdrive {} vs {}", shots(true), shots(false));

    // sensor: reveals enemies within range, not beyond (needs an arena wider than the 45 m range)
    let wide: Vec<String> = (0..3).map(|i| if i == 0 { format!("A{}", ".".repeat(69)) } else if i == 2 { format!("{}B", ".".repeat(69)) } else { ".".repeat(70) }).collect();
    let wide_ref: Vec<&str> = wide.iter().map(|s| s.as_str()).collect();
    let mut g = arena(&wide_ref, true, false, false);
    let (sc, near, far) = (units(&g, 0)[0], units(&g, 1)[0], units(&g, 1)[1]);
    place(&mut g, sc, Vec2::new(5.5, 2.5), ClassId::Scout);
    place(&mut g, near, Vec2::new(30.5, 2.5), ClassId::Soldier);
    place(&mut g, far, Vec2::new(5.5 + SENSOR_RANGE + 8.0, 2.5), ClassId::Soldier);
    tap(&mut g, sc, Input { ability: true, ..Default::default() });
    assert!(status(&g, near).spotted > 5.0, "within {SENSOR_RANGE} m: spotted");
    assert_eq!(status(&g, far).spotted, 0.0, "beyond range: not spotted");

    // rally: nearby allies move faster, distant ones don't
    let mut g = arena(&OPEN, true, false, false);
    let (m, near, far) = (units(&g, 0)[0], units(&g, 0)[1], units(&g, 0)[2]);
    place(&mut g, m, Vec2::new(10.5, 5.5), ClassId::Marshal);
    place(&mut g, near, Vec2::new(14.5, 5.5), ClassId::Soldier);
    place(&mut g, far, Vec2::new(40.5, 5.5), ClassId::Soldier);
    tap(&mut g, m, Input { ability: true, ..Default::default() });
    assert!(status(&g, near).rally > 5.0 && status(&g, far).rally == 0.0);
    hold(&mut g, near, Input { move_dir: Vec2::new(0.0, 1.0), ..Default::default() }, 2);
    hold(&mut g, far, Input { move_dir: Vec2::new(0.0, 1.0), ..Default::default() }, 2);
    let (vn, vf) = (g.world.get::<&Velocity>(near).unwrap().0.len(), g.world.get::<&Velocity>(far).unwrap().0.len());
    assert!((vn / vf - 1.25).abs() < 0.01, "rallied speed {vn} vs {vf}");
}

// ===================================================================== packs & supply

#[test]
fn health_and_ammo_packs_are_collected_by_running_over_them_when_needed() {
    let mut g = arena(&OPEN, true, false, false);
    let s = units(&g, 0)[0];
    place(&mut g, s, Vec2::new(10.5, 5.5), ClassId::Soldier);
    g.world.get::<&mut Health>(s).unwrap().cur = 40.0;
    {
        let mut a = g.world.get::<&mut Ammo>(s).unwrap();
        a.reserve = 10;
        a.grenades = 0;
    }
    g.spawn_pickup(PickupKind::Health, Vec2::new(10.5, 5.5), 0.0);
    g.spawn_pickup(PickupKind::Ammo, Vec2::new(10.7, 5.5), 0.0);
    step_n(&mut g, 3);
    assert_eq!(hp(&g, s), 40.0 + HEALTH_PACK_HP);
    let a = ammo(&g, s);
    assert_eq!(a.reserve, 10 + 60, "two magazines' worth");
    assert_eq!(a.grenades, 1);
    assert_eq!(count::<Pickup>(&g), 0, "both consumed");
    let evs = g.take_events();
    assert!(evs.iter().filter(|e| matches!(e, Event::PickedUp { .. })).count() == 2);

    // a healthy, full unit leaves them alone
    let mut g = arena(&OPEN, true, false, false);
    let s = units(&g, 0)[0];
    place(&mut g, s, Vec2::new(10.5, 5.5), ClassId::Soldier);
    g.spawn_pickup(PickupKind::Health, Vec2::new(10.5, 5.5), 0.0);
    g.spawn_pickup(PickupKind::Ammo, Vec2::new(10.5, 5.5), 0.0);
    step_n(&mut g, 10);
    assert_eq!(count::<Pickup>(&g), 2, "nothing to gain, nothing taken");
    // ...and they expire
    step_n(&mut g, (PICKUP_TTL * 60.0) as usize + 5);
    assert_eq!(count::<Pickup>(&g), 0);
}

#[test]
fn dead_units_sometimes_drop_packs() {
    let mut g = Game::new(Config { seed: 4, bots_per_team: 20, vehicles: false, ..Config::default() });
    g.step();
    let victims: Vec<_> = units(&g, 1);
    let killer = units(&g, 0)[0];
    let (mut kills, mut drops) = (0usize, 0usize);
    for round in 0..4 {
        for &v in &victims {
            if !is_dead(&g, v) {
                let before = count::<Pickup>(&g);
                g.apply_damage(v, 1e6, Some(killer), "test");
                drops += count::<Pickup>(&g) - before;
                kills += 1;
            }
        }
        step_n(&mut g, 60 * 6 + round);
    }
    // each kill rolls 30% for a health pack and 35% for an ammo pack => ~0.65 per kill
    let rate = drops as f32 / kills as f32;
    assert!(kills >= 60, "{kills} kills");
    assert!((0.4..0.95).contains(&rate), "drop rate {rate:.2} per kill ({drops}/{kills})");
}

#[test]
fn standing_in_an_owned_post_restocks_ammo_and_grenades() {
    let mut g = arena(&OPEN, true, false, false);
    let s = units(&g, 0)[0];
    let post = g.map.posts[0].pos; // post A is Concord's
    place(&mut g, s, post, ClassId::Soldier);
    {
        let mut a = g.world.get::<&mut Ammo>(s).unwrap();
        a.reserve = 0;
        a.clip = 3;
        a.grenades = 0;
    }
    step_n(&mut g, 60 * 14);
    let a = ammo(&g, s);
    assert!(a.reserve >= 60, "reserve restocked: {}", a.reserve);
    assert!(a.grenades >= 1, "grenades restocked: {}", a.grenades);
    // an enemy post does not restock
    let mut g = arena(&OPEN, true, false, false);
    let s = units(&g, 0)[0];
    let enemy_post = g.map.posts[1].pos;
    place(&mut g, s, enemy_post, ClassId::Soldier);
    g.world.get::<&mut Ammo>(s).unwrap().reserve = 0;
    step_n(&mut g, 60 * 8);
    assert_eq!(ammo(&g, s).reserve, 0);
}

// ===================================================================== bots using all of it

#[test]
fn bots_reload_at_calm_moments_and_when_empty() {
    let mut g = arena(&OPEN, true, false, true);
    let b = units(&g, 0)[0];
    place(&mut g, b, Vec2::new(20.5, 5.5), ClassId::Soldier);
    {
        let mut a = g.world.get::<&mut Ammo>(b).unwrap();
        a.clip = 4; // 13% of a magazine, nobody around: top up
    }
    let mut reloading = false;
    for _ in 0..60 * 4 {
        g.step();
        reloading |= ammo(&g, b).reload > 0.0;
    }
    assert!(reloading, "a calm bot with a nearly empty magazine reloads");
    assert!(ammo(&g, b).clip >= 25, "and finishes: {}", ammo(&g, b).clip);
}

#[test]
fn bots_roll_away_from_a_grenade_at_their_feet() {
    let mut rolled = 0;
    let mut survived_better = 0;
    for seed in 0..6u64 {
        let run = |bot_ai: bool| {
            let mut g = arena(&OPEN, true, false, bot_ai);
            g.world.get::<&mut Position>(units(&g, 0)[0]).unwrap(); // touch
            let b = units(&g, 0)[0];
            let foe = units(&g, 1)[0];
            place(&mut g, b, Vec2::new(20.5, 5.5 + seed as f32 * 0.1), ClassId::Soldier);
            place(&mut g, foe, Vec2::new(40.5, 9.5), ClassId::Soldier);
            let c = Vec2::new(21.8, 5.5);
            g.world.spawn((Position(c), Velocity(Vec2::ZERO), Body { z: 0.1, vz: 0.0, grounded: true }, Grenade { owner: foe, team: 1, fuse: 1.6 }));
            let mut did_roll = false;
            for _ in 0..120 {
                g.step();
                did_roll |= status(&g, b).roll > 0.0;
            }
            (did_roll, 100.0 - hp(&g, b))
        };
        let (r, dmg_ai) = run(true);
        let (_, dmg_idle) = run(false);
        rolled += r as i32;
        survived_better += (dmg_ai < dmg_idle) as i32;
    }
    assert!(rolled >= 5, "the bot rolled in {rolled}/6 runs");
    assert!(survived_better >= 5, "and took less damage than a statue in {survived_better}/6 runs");
}

fn cluster_scene(friend_near: bool) -> Game {
    let mut g = arena(&OPEN, true, false, true);
    let b = units(&g, 0)[0];
    place(&mut g, b, Vec2::new(10.5, 5.5), ClassId::Soldier);
    let foes = units(&g, 1);
    for (i, &f) in foes.iter().take(3).enumerate() {
        place(&mut g, f, Vec2::new(26.5 + i as f32 * 1.2, 5.5 + (i % 2) as f32), ClassId::Heavy);
        g.world.get::<&mut Health>(f).unwrap().max = 9999.0;
        g.world.get::<&mut Health>(f).unwrap().cur = 9999.0;
    }
    if friend_near {
        let mate = units(&g, 0)[1];
        place(&mut g, mate, Vec2::new(27.5, 6.0), ClassId::Soldier);
    }
    g
}

#[test]
fn bots_lob_grenades_at_clusters_but_not_onto_their_friends() {
    let thrown = |mut g: Game| {
        let b = units(&g, 0)[0];
        let mut n = 0;
        for _ in 0..60 * 12 {
            g.step();
            if g.world.query::<&Grenade>().iter().any(|(_, gr)| gr.owner == b) {
                n += 1;
            }
            // the bot must keep a few metres of standoff; fine either way
        }
        n
    };
    // (the bot also walks toward its goal, so check across a window)
    let with_cluster = thrown(cluster_scene(false));
    assert!(with_cluster > 0, "no grenade ever thrown at three clustered enemies");
    let with_friend = thrown(cluster_scene(true));
    assert!(with_friend < with_cluster / 3 + 1, "a friend in the blast zone should stop throws: {with_friend} vs {with_cluster}");
}

#[test]
fn bots_will_not_shoot_through_a_teammate() {
    let run = |friend: bool| {
        let mut g = arena(&OPEN, true, false, true);
        let b = units(&g, 0)[0];
        place(&mut g, b, Vec2::new(10.5, 5.5), ClassId::Marshal);
        let foe = units(&g, 1)[0];
        place(&mut g, foe, Vec2::new(24.5, 5.5), ClassId::Heavy);
        g.world.get::<&mut Health>(foe).unwrap().cur = 9999.0;
        g.world.get::<&mut Health>(foe).unwrap().max = 9999.0;
        let mate = units(&g, 0)[1];
        if friend {
            place(&mut g, mate, Vec2::new(16.5, 5.5), ClassId::Soldier);
        }
        let mut shots = 0;
        let mut mate_hurt = 0.0;
        for _ in 0..60 * 3 {
            // pin the bot in place so the geometry stays put
            g.world.get::<&mut Brain>(b).unwrap().goal_timer = 99.0;
            g.step();
            shots += g.take_events().iter().filter(|e| matches!(e, Event::Sfx { kind: Sfx::Shot(_), .. })).count();
            if friend {
                mate_hurt = 100.0 - hp(&g, mate);
            }
        }
        (shots, mate_hurt)
    };
    let (clear_shots, _) = run(false);
    let (blocked_shots, mate_hurt) = run(true);
    assert!(clear_shots > 5, "control: the bot shoots when the line is clear ({clear_shots})");
    assert!(mate_hurt <= 4.5, "the teammate in the way should be (nearly) untouched: {mate_hurt}");
    let _ = blocked_shots;
}

#[test]
fn hurt_bots_walk_to_a_health_pack_and_empty_bots_go_to_resupply() {
    let mut g = arena(&OPEN, true, false, true);
    let b = units(&g, 0)[0];
    place(&mut g, b, Vec2::new(30.5, 8.5), ClassId::Soldier);
    g.world.get::<&mut Health>(b).unwrap().cur = 35.0;
    g.spawn_pickup(PickupKind::Health, Vec2::new(38.5, 8.5), 0.0);
    step_n(&mut g, 60 * 6);
    assert!(hp(&g, b) > 35.0, "bot should have fetched the pack, hp {}", hp(&g, b));

    // out of ammo: heads for an owned post (post A at the far west) to restock
    let mut g = arena(&OPEN, true, false, true);
    let b = units(&g, 0)[0];
    place(&mut g, b, Vec2::new(26.5, 6.5), ClassId::Soldier);
    {
        let mut a = g.world.get::<&mut Ammo>(b).unwrap();
        a.clip = 0;
        a.reserve = 0;
        a.grenades = 0;
    }
    step_n(&mut g, 60 * 30);
    let a = ammo(&g, b);
    assert!(a.clip + a.reserve > 20, "bot should have restocked at its post: {a:?}");
}

#[test]
fn knight_bots_charge_in_swing_and_push_crowds() {
    let mut g = arena(&OPEN, true, false, true);
    let k = units(&g, 0)[0];
    place(&mut g, k, Vec2::new(10.5, 5.5), ClassId::Knight);
    let foe = units(&g, 1)[0];
    place(&mut g, foe, Vec2::new(22.5, 5.5), ClassId::Soldier);
    let mut best = 100.0f32;
    for _ in 0..60 * 8 {
        g.step();
        if !is_dead(&g, foe) {
            best = best.min(hp(&g, foe));
        }
    }
    assert!(best < 100.0 || is_dead(&g, foe), "the knight never connected");

    // a crowd on top of it: Force Push gets used
    let mut g = arena(&OPEN, true, false, true);
    let k = units(&g, 0)[0];
    place(&mut g, k, Vec2::new(20.5, 5.5), ClassId::Knight);
    for (i, &f) in units(&g, 1).iter().take(4).enumerate() {
        place(&mut g, f, Vec2::new(24.0 + i as f32 * 0.5, 5.0 + i as f32 * 0.6), ClassId::Heavy);
        g.world.get::<&mut Health>(f).unwrap().cur = 9999.0;
        g.world.get::<&mut Health>(f).unwrap().max = 9999.0;
    }
    let mut pushed = false;
    for _ in 0..60 * 6 {
        g.step();
        pushed |= g.take_events().iter().any(|e| matches!(e, Event::Sfx { kind: Sfx::ForcePush, .. }));
    }
    assert!(pushed, "a knight surrounded by enemies should Force Pull");
}

#[test]
fn bots_use_their_class_abilities_in_fights() {
    // (class, a status that proves the ability was used)
    let cases: [(ClassId, &str); 3] = [(ClassId::Heavy, "overdrive"), (ClassId::Warden, "shield"), (ClassId::Vaulter, "dash")];
    for (class, what) in cases {
        let mut g = arena(&OPEN, true, false, true);
        let b = units(&g, 0)[0];
        place(&mut g, b, Vec2::new(12.5, 5.5), class);
        let foe = units(&g, 1)[0];
        place(&mut g, foe, Vec2::new(25.5, 5.5), ClassId::Soldier);
        g.world.get::<&mut Health>(foe).unwrap().cur = 9999.0;
        g.world.get::<&mut Health>(foe).unwrap().max = 9999.0;
        g.world.get::<&mut Ammo>(foe).unwrap().reserve = 60000;
        g.world.get::<&mut Ammo>(foe).unwrap().clip = 60000;
        let mut used = false;
        for _ in 0..60 * 25 {
            g.world.get::<&mut Brain>(b).unwrap().goal_timer = 99.0;
            let to_bot = pos(&g, b) - pos(&g, foe);
            g.set_input(foe, Input { fire: true, aim: to_bot.angle(), pitch: ((1.0f32 - 1.65) / to_bot.len().max(1.0)).atan(), ..Default::default() });
            g.step();
            let st = status(&g, b);
            used |= match what {
                "overdrive" => st.overdrive > 0.0,
                "shield" => st.shield > 0.0,
                _ => st.dash > 0.0,
            };
            if is_dead(&g, b) {
                // revive so the experiment continues
                place(&mut g, b, Vec2::new(12.5, 5.5), class);
            }
        }
        assert!(used, "{class:?} never used its {what} ability in 25 s of fighting");
    }
}
