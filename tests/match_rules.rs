//! Integration tests: rules, determinism and whole-match behaviour.

use holofront::classes::{def, roster, ClassId};
use holofront::components::*;
use holofront::game::*;
use holofront::math::Vec2;
use holofront::{Config, Game};

fn small(seed: u64) -> Game {
    Game::new(Config { seed, bots_per_team: 6, vehicles: false, ..Config::default() })
}

/// Teleport a unit into a given state (test helper).
fn place(g: &mut Game, e: hecs::Entity, pos: Vec2, class: ClassId) {
    let d = def(class);
    let (p, hp, c, life) = g.world.query_one_mut::<(&mut Position, &mut Health, &mut Class, &mut Life)>(e).unwrap();
    p.0 = pos;
    *hp = Health { cur: d.health, max: d.health };
    c.0 = class;
    *life = Life::Alive;
}

fn units_of(g: &Game, team: u8) -> Vec<hecs::Entity> {
    g.world.query::<&Team>().iter().filter(|(_, t)| t.0 == team).map(|(e, _)| e).collect()
}

/// Make every unit of both teams inert and parked far away so a test can stage a scenario.
fn quiesce(g: &mut Game) {
    for (_, (life, pos)) in g.world.query_mut::<(&mut Life, &mut Position)>() {
        *life = Life::Dead { timer: 1e9 };
        pos.0 = Vec2::new(1.5, 1.5);
    }
    let bots: Vec<_> = g.world.query::<&Brain>().iter().map(|(e, _)| e).collect();
    for e in bots {
        let _ = g.world.remove_one::<Brain>(e);
    }
}

fn state_hash(g: &Game) -> u64 {
    let mut h = 1469598103934665603u64;
    let mut mix = |v: u64| h = (h ^ v).wrapping_mul(1099511628211);
    mix(g.tick);
    mix(g.tickets[0] as u64);
    mix(g.tickets[1] as u64);
    for (_, (p, hp)) in g.world.query::<(&Position, &Health)>().iter() {
        mix(p.0.x.to_bits() as u64);
        mix(p.0.y.to_bits() as u64);
        mix(hp.cur.to_bits() as u64);
    }
    h
}

#[test]
fn same_seed_is_bit_for_bit_deterministic() {
    let (mut a, mut b) = (small(42), small(42));
    for _ in 0..60 * 40 {
        a.step();
        b.step();
    }
    assert_eq!(state_hash(&a), state_hash(&b));
    let mut c = small(43);
    for _ in 0..60 * 40 {
        c.step();
    }
    assert_ne!(state_hash(&a), state_hash(&c), "different seeds should diverge");
}

#[test]
fn units_spawn_alive_at_owned_posts_with_valid_classes() {
    let mut g = small(1);
    for _ in 0..5 {
        g.step();
    }
    for (_, (life, team, class, pos)) in g.world.query::<(&Life, &Team, &Class, &Position)>().iter() {
        assert!(matches!(life, Life::Alive));
        assert!(roster(team.0).contains(&class.0));
        assert!(!g.map.circle_blocked(pos.0, UNIT_RADIUS * 0.99), "spawned inside a wall");
        // the starting post of each team is its landing zone
        let home = g.map.posts[if team.0 == 0 { 0 } else { 4 }].pos;
        assert!(pos.0.dist(home) < 5.0, "spawned away from home post: {:?}", pos.0);
    }
}

#[test]
fn units_never_end_up_inside_walls_or_off_map() {
    let mut g = small(9);
    for _ in 0..60 * 90 {
        g.step();
    }
    // height-aware: a unit that hopped onto a 1 m crate is standing on it, not inside it
    for (_, (p, b, life)) in g.world.query::<(&Position, &Body, &Life)>().iter() {
        if matches!(life, Life::Alive) {
            assert!(!g.map.circle_blocked_z(p.0, UNIT_RADIUS * 0.9, b.z), "unit embedded in wall at {:?} (feet z {:.2})", p.0, b.z);
        }
    }
}

#[test]
fn every_death_costs_exactly_one_ticket_for_that_team() {
    let mut g = small(5);
    let mut deaths = [0i32; 2];
    for _ in 0..60 * 60 {
        g.step();
        for ev in g.take_events() {
            if let Event::Kill { victim, .. } = ev {
                deaths[g.team_of(victim).unwrap() as usize] += 1;
            }
        }
    }
    // Bleed can remove additional tickets, deaths alone can never remove fewer.
    for t in 0..2 {
        assert!(g.config.tickets - g.tickets[t] >= deaths[t], "team {t}: lost {} tickets for {} deaths", g.config.tickets - g.tickets[t], deaths[t]);
    }
}

#[test]
fn full_match_terminates_with_a_winner_and_captures_happen() {
    let mut g = Game::new(Config { seed: 3, ..Config::default() });
    let mut captures = 0;
    while g.outcome.is_none() && g.time < 1500.0 {
        g.step();
        captures += g.take_events().iter().filter(|e| matches!(e, Event::PostCaptured { .. })).count();
    }
    let o = g.outcome.expect("match must end");
    assert!(o.winner.is_some() || o.reason == EndReason::TimeLimit);
    assert!(captures >= 2, "bots should be capturing posts, saw {captures}");
    assert!(g.time > 120.0, "match was over implausibly fast: {:.0}s", g.time);
}

#[test]
fn bots_do_not_idle_when_outside_post_zones() {
    let mut g = Game::new(Config { seed: 12, ..Config::default() });
    for _ in 0..60 * 120 {
        g.step();
    }
    // Sample displacement over 5 more seconds for bots outside every zone.
    let before: Vec<(hecs::Entity, Vec2)> =
        g.world.query::<(&Position, &Life, &Brain)>().iter().filter(|(_, (_, l, _))| matches!(l, Life::Alive)).map(|(e, (p, _, _))| (e, p.0)).collect();
    for _ in 0..300 {
        g.step();
    }
    let (mut idle, mut total) = (0, 0);
    for (e, p0) in before {
        if let Ok(p1) = g.world.get::<&Position>(e) {
            if matches!(*g.world.get::<&Life>(e).unwrap(), Life::Alive) && !g.map.posts.iter().any(|d| p0.dist(d.pos) < holofront::map::POST_RADIUS) {
                total += 1;
                if p0.dist(p1.0) < 0.5 {
                    idle += 1;
                }
            }
        }
    }
    assert!(total > 0 && (idle as f32) < 0.25 * total as f32, "{idle}/{total} bots idle outside post zones");
}

// ------------------------------------------------------------------ conquest rules

#[test]
fn standing_in_a_neutral_post_captures_it_and_awards_points() {
    let mut g = small(1);
    quiesce(&mut g);
    let centre = g.map.posts[2].pos; // post C, starts neutral
    assert_eq!(g.posts[2].owner, None);
    let e = units_of(&g, 0)[0];
    place(&mut g, e, centre, ClassId::Soldier);
    let mut captured = false;
    for _ in 0..60 * 30 {
        g.step();
        captured |= g.take_events().iter().any(|ev| matches!(ev, Event::PostCaptured { post: 2, team: 0 }));
        if captured {
            break;
        }
    }
    assert!(captured, "post never captured");
    assert_eq!(g.posts[2].owner, Some(0));
    let s = *g.world.get::<&Score>(e).unwrap();
    assert_eq!((s.captures, s.points), (1, CAPTURE_POINTS));
}

#[test]
fn contested_posts_do_not_progress_and_more_units_capture_faster() {
    let mut g = small(1);
    quiesce(&mut g);
    let centre = g.map.posts[2].pos;
    let (a, b) = (units_of(&g, 0)[0], units_of(&g, 1)[0]);
    place(&mut g, a, centre, ClassId::Soldier);
    place(&mut g, b, centre + Vec2::new(1.0, 0.0), ClassId::Soldier);
    for _ in 0..60 * 5 {
        g.step();
    }
    assert_eq!(g.posts[2].control, 0.0, "equal numbers must stalemate");

    // 3v1 swings toward team 0 at 2x the solo rate.
    let extra = units_of(&g, 0);
    place(&mut g, extra[1], centre + Vec2::new(0.0, 1.0), ClassId::Soldier);
    place(&mut g, extra[2], centre + Vec2::new(0.0, -1.0), ClassId::Soldier);
    for _ in 0..60 {
        g.step();
    }
    let expected = -CAPTURE_RATE * 2.0 * 1.0;
    assert!((g.posts[2].control - expected).abs() < 0.01, "control {} vs expected {}", g.posts[2].control, expected);
}

#[test]
fn an_owned_post_must_be_neutralised_before_the_enemy_can_take_it() {
    let mut g = small(1);
    quiesce(&mut g);
    let home = g.map.posts[0].pos; // post A starts Concord-owned
    assert_eq!(g.posts[0].owner, Some(0));
    let e = units_of(&g, 1)[0];
    place(&mut g, e, home, ClassId::Soldier);
    let mut order = vec![];
    for _ in 0..60 * 60 {
        g.step();
        for ev in g.take_events() {
            match ev {
                Event::PostNeutralized { post: 0, previous: 0 } => order.push("neutral"),
                Event::PostCaptured { post: 0, team: 1 } => order.push("captured"),
                _ => {}
            }
        }
    }
    assert_eq!(order, vec!["neutral", "captured"]);
}

#[test]
fn majority_of_posts_bleeds_enemy_tickets() {
    let mut g = small(1);
    quiesce(&mut g);
    for i in 0..3 {
        g.posts[i].owner = Some(0);
        g.posts[i].control = -1.0;
    }
    let before = g.tickets;
    for _ in 0..60 * 20 {
        g.step();
    }
    assert_eq!(g.tickets[0], before[0], "the majority holder must not bleed");
    let lost = before[1] - g.tickets[1];
    assert!((1..=3).contains(&lost), "expected ~2 tickets bled in 20s at 3/5 posts, got {lost}");
}

#[test]
fn holding_every_post_long_enough_wins_by_domination() {
    let mut g = Game::new(Config { seed: 1, bots_per_team: 2, domination_secs: 5.0, vehicles: false, ..Config::default() });
    quiesce(&mut g);
    for p in g.posts.iter_mut() {
        p.owner = Some(1);
        p.control = 1.0;
    }
    for _ in 0..60 * 6 {
        g.step();
    }
    assert_eq!(g.outcome, Some(Outcome { winner: Some(1), reason: EndReason::Domination }));
}

#[test]
fn running_out_of_tickets_ends_the_match() {
    let mut g = small(1);
    quiesce(&mut g);
    g.tickets[0] = 0;
    g.step();
    assert_eq!(g.outcome, Some(Outcome { winner: Some(1), reason: EndReason::TicketsDepleted }));
}

// ------------------------------------------------------------------ combat

#[test]
fn a_rifle_bolt_kills_after_enough_hits_and_credits_the_shooter() {
    let mut g = small(1);
    quiesce(&mut g);
    let (shooter, victim) = (units_of(&g, 0)[0], units_of(&g, 1)[0]);
    let spot = g.map.posts[2].pos;
    place(&mut g, shooter, spot, ClassId::Soldier);
    place(&mut g, victim, spot + Vec2::new(8.0, 0.0), ClassId::Soldier);
    let tickets = g.tickets[1];
    for _ in 0..60 * 12 {
        g.set_input(shooter, Input { aim: 0.0, fire: true, ..Default::default() });
        g.step();
        if matches!(*g.world.get::<&Life>(victim).unwrap(), Life::Dead { .. }) {
            break;
        }
    }
    assert!(matches!(*g.world.get::<&Life>(victim).unwrap(), Life::Dead { .. }), "victim never died");
    assert_eq!(g.tickets[1], tickets - 1);
    let s = *g.world.get::<&Score>(shooter).unwrap();
    assert_eq!((s.kills, s.points), (1, KILL_POINTS));
}

/// Two rooms joined only by a doorway far from the firing line; `wall` decides whether the
/// partition between shooter (x=3.5) and victim (x=10.5) exists on the line y=3.5.
fn shootout(wall: bool) -> f32 {
    let mid = if wall { "#" } else { "." };
    let src = format!(
        "; name: T\n; terrain: flat\n; post A owner=0 name=A\n; post B owner=1 name=B\n\
#############\n#A....{m}...B.#\n#.....{m}.....#\n#.....{m}.....#\n#.....{m}.....#\n#.....{m}.....#\n#...........#\n#############\n",
        m = mid
    );
    let map = holofront::map::Map::parse(&src).unwrap();
    let mut g = Game::with_map(map, Config { seed: 1, bots_per_team: 2, vehicles: false, ..Config::default() });
    quiesce(&mut g);
    let (shooter, victim) = (units_of(&g, 0)[0], units_of(&g, 1)[0]);
    place(&mut g, shooter, Vec2::new(3.5, 3.5), ClassId::Soldier);
    place(&mut g, victim, Vec2::new(10.5, 3.5), ClassId::Soldier);
    for _ in 0..60 * 2 {
        g.set_input(shooter, Input { aim: 0.0, fire: true, ..Default::default() });
        g.step();
    }
    let hp = g.world.get::<&Health>(victim).unwrap().cur;
    hp
}

#[test]
fn walls_stop_bolts() {
    let open = shootout(false);
    let walled = shootout(true);
    assert!(open < 100.0, "control: the unobstructed shooter must land hits (hp {open})");
    assert_eq!(walled, 100.0, "the wall must absorb every bolt");
}

fn rocket_scenario(friendly_fire: bool) -> (bool, f32) {
    let mut g = Game::new(Config { seed: 1, bots_per_team: 6, vehicles: false, friendly_fire, ..Config::default() });
    quiesce(&mut g);
    let heavy = units_of(&g, 0)[0];
    let friend = units_of(&g, 0)[1];
    let (e1, e2) = (units_of(&g, 1)[0], units_of(&g, 1)[1]);
    let s = g.map.posts[2].pos;
    place(&mut g, heavy, s, ClassId::Heavy);
    place(&mut g, e1, s + Vec2::new(12.0, 0.0), ClassId::Soldier);
    place(&mut g, e2, s + Vec2::new(12.0, 1.2), ClassId::Soldier);
    place(&mut g, friend, s + Vec2::new(12.0, -1.2), ClassId::Soldier);
    for _ in 0..60 * 4 {
        g.set_input(heavy, Input { aim: 0.0, fire: true, ..Default::default() });
        g.step();
        let h1 = g.world.get::<&Health>(e1).unwrap().cur;
        let h2 = g.world.get::<&Health>(e2).unwrap().cur;
        if h1 < 100.0 && h2 < 100.0 {
            return (true, g.world.get::<&Health>(friend).unwrap().cur);
        }
    }
    (false, 100.0)
}

#[test]
fn rocket_splash_hits_groups_and_respects_the_friendly_fire_setting() {
    let (hit_both, friend_hp) = rocket_scenario(false);
    assert!(hit_both, "rocket never damaged both enemies");
    assert_eq!(friend_hp, 100.0, "friendly fire off: teammates are safe");
    let (hit_both, friend_hp) = rocket_scenario(true);
    assert!(hit_both);
    assert!(friend_hp < 100.0, "friendly fire on (the default): the blast hurts the teammate ({friend_hp})");
}

#[test]
fn shield_cuts_damage_by_eighty_percent() {
    let mut g = small(1);
    quiesce(&mut g);
    let w = units_of(&g, 1)[0];
    let s = g.map.posts[2].pos;
    place(&mut g, w, s, ClassId::Warden);
    g.world.get::<&mut Status>(w).unwrap().shield = 2.0;
    let killer = units_of(&g, 0)[0];
    g.apply_damage(w, 50.0, Some(killer), "test");
    let hp = g.world.get::<&Health>(w).unwrap();
    assert!((hp.max - hp.cur - 10.0).abs() < 1e-3, "took {}", hp.max - hp.cur);
}

#[test]
fn engineer_mines_are_capped_and_hurt_enemies() {
    let mut g = small(1);
    quiesce(&mut g);
    let eng = units_of(&g, 0)[0];
    let s = g.map.posts[2].pos;
    place(&mut g, eng, s, ClassId::Engineer);
    for t in 0..60 * 30 {
        // abilities fire on the press, so tap the button
        g.set_input(eng, Input { ability: t % 8 < 4, ..Default::default() });
        g.step();
    }
    assert_eq!(g.world.query::<&Mine>().iter().count(), holofront::classes::MAX_MINES);

    let victim = units_of(&g, 1)[0];
    place(&mut g, victim, s + Vec2::new(0.5, 0.0), ClassId::Soldier);
    g.set_input(eng, Input::default());
    g.step();
    let hp = g.world.get::<&Health>(victim).unwrap().cur;
    assert!(hp < 100.0, "mine should have detonated, hp = {hp}");
}

#[test]
fn locked_classes_cannot_be_selected_by_the_player() {
    let mut g = Game::new(Config { seed: 1, bots_per_team: 3, with_player: true, ..Config::default() });
    assert!(g.set_player_class(ClassId::Heavy));
    assert!(!g.set_player_class(ClassId::Marshal), "locked until 20 points");
    assert!(!g.set_player_class(ClassId::Warden), "not on Concord's roster");
    let p = g.player.unwrap();
    g.world.get::<&mut Score>(p).unwrap().points = 25;
    assert!(g.set_player_class(ClassId::Marshal));
}

#[test]
fn dead_units_respawn_after_the_delay_at_an_owned_post() {
    let mut g = small(1);
    g.step();
    let victim = units_of(&g, 0)[0];
    let killer = units_of(&g, 1)[0];
    g.apply_damage(victim, 1e6, Some(killer), "test");
    assert!(matches!(*g.world.get::<&Life>(victim).unwrap(), Life::Dead { .. }));
    for _ in 0..(RESPAWN_DELAY * 60.0) as usize - 5 {
        g.step();
    }
    assert!(matches!(*g.world.get::<&Life>(victim).unwrap(), Life::Dead { .. }), "respawned too early");
    for _ in 0..20 {
        g.step();
    }
    assert!(matches!(*g.world.get::<&Life>(victim).unwrap(), Life::Alive));
}

#[test]
fn capture_pacing_a_lone_unit_flips_a_neutral_post_in_about_twelve_seconds() {
    // Pins real-time feel independently of the tuning constant's name.
    let mut g = small(1);
    quiesce(&mut g);
    let centre = g.map.posts[2].pos;
    let e = units_of(&g, 0)[0];
    place(&mut g, e, centre, ClassId::Soldier);
    let mut secs = None;
    for _ in 0..60 * 40 {
        g.step();
        if g.take_events().iter().any(|ev| matches!(ev, Event::PostCaptured { post: 2, .. })) {
            secs = Some(g.time);
            break;
        }
    }
    let secs = secs.expect("never captured");
    assert!((10.0..15.0).contains(&secs), "took {secs:.1}s");
}
