//! Bot AI. Each bot is an entity with a `Brain` component; this system writes its `Input`.
//!
//! Layers (cheap, staggered, deterministic):
//!  * Goal:    pick a command post (distance via flow field, crowding, threat, stickiness),
//!             or an owned post when out of ammo.
//!  * Target:  nearest enemy with a 3D line of sight (cloaked enemies only seen up close).
//!  * Steer:   follow the post's flow field, strafe/hold depending on class and situation.
//!  * Skill:   per-bot turn speed + aim jitter, so squads aren't aimbots.
//!  * Care:    friendly fire is on, so bots hold fire when a teammate is in the line of fire and
//!             never lob grenades onto friends.
//!  * Tricks:  reload at sensible moments, roll away from grenades / rockets / when hurt or dry,
//!             throw grenades at clusters and at where an enemy was last seen, grab nearby health
//!             and ammo packs, restock at owned posts, and use each class's special ability.
//!  * Armor:   bots seated in a hover tank drive it along a wide-clearance flow field and
//!             fight with the turret; Heavies prefer to hunt enemy vehicles.

use hecs::Entity;

use crate::classes::*;
use crate::components::*;
use crate::game::{Game, PostState, CHEST_HEIGHT, DT, EYE_HEIGHT};
use crate::map::{FlowField, Map, POST_RADIUS};
use crate::math::{angle_diff, Vec2, Vec3};
use crate::rng::Rng;

struct Snap {
    e: Entity,
    pos: Vec2,
    /// Height of the target's aim point (chest, or hull centre for vehicles).
    aim_z: f32,
    vel: Vec2,
    team: u8,
    cloaked: bool,
    vehicle: bool,
}

struct Env<'a> {
    map: &'a Map,
    fields: &'a [FlowField],
    wide: &'a [FlowField],
    posts: &'a [PostState],
    units: &'a [Snap],
    /// (position, fuse seconds left) of every live grenade.
    grenades: &'a [(Vec2, f32)],
    /// (position, velocity) of every explosive shell/rocket in flight.
    rockets: &'a [(Vec2, Vec2)],
    packs: &'a [(Vec2, PickupKind)],
    /// Enemy mines (they only trigger for the other team).
    mines: &'a [(Vec2, u8)],
}

impl Game {
    pub(crate) fn ai_system(&mut self) {
        let Game { world, map, fields, wide_fields, posts, rng, .. } = self;

        let mut units: Vec<Snap> = world
            .query::<(&Position, &Velocity, &Body, &Team, &Life, &Status)>()
            .iter()
            .filter(|(_, (_, _, _, _, l, _))| matches!(l, Life::Alive))
            .map(|(e, (p, v, b, t, _, s))| Snap { e, pos: p.0, aim_z: b.z + CHEST_HEIGHT, vel: v.0, team: t.0, cloaked: s.cloak > 0.0, vehicle: false })
            .collect();
        for (e, (p, b, v)) in world.query::<(&Position, &Body, &Vehicle)>().iter() {
            if v.hp > 0.0 {
                units.push(Snap {
                    e,
                    pos: p.0,
                    aim_z: b.z + HOVER_TANK.hover + 1.0,
                    vel: Vec2::from_angle(v.heading) * v.speed,
                    team: v.team,
                    cloaked: false,
                    vehicle: true,
                });
            }
        }
        let grenades: Vec<(Vec2, f32)> = world.query::<(&Position, &Grenade)>().iter().map(|(_, (p, g))| (p.0, g.fuse)).collect();
        let rockets: Vec<(Vec2, Vec2)> = world.query::<(&Position, &Velocity, &Projectile)>().iter().filter(|(_, (_, _, pr))| pr.splash > 0.0).map(|(_, (p, v, _))| (p.0, v.0)).collect();
        let packs: Vec<(Vec2, PickupKind)> = world.query::<(&Position, &Pickup)>().iter().map(|(_, (p, k))| (p.0, k.kind)).collect();
        let mines: Vec<(Vec2, u8)> = world.query::<(&Position, &Mine)>().iter().map(|(_, (p, m))| (p.0, m.team)).collect();

        let mut assigned = [vec![0u32; posts.len()], vec![0u32; posts.len()]];
        let mut foot: Vec<Entity> = Vec::new();
        let mut driving: Vec<(Entity, Entity)> = Vec::new();
        for (e, (b, t, l)) in world.query::<(&Brain, &Team, &Life)>().iter() {
            match l {
                Life::Alive => foot.push(e),
                Life::Seated { vehicle } => driving.push((e, *vehicle)),
                Life::Dead { .. } => continue,
            }
            if let Some(g) = b.goal {
                assigned[t.0 as usize][g] += 1;
            }
        }

        let env = Env { map, fields, wide: wide_fields, posts, units: &units, grenades: &grenades, rockets: &rockets, packs: &packs, mines: &mines };
        for e in foot {
            let Ok((brain, input, pos, team, class, hp, cd, st, body, ammo)) =
                world.query_one_mut::<(&mut Brain, &mut Input, &Position, &Team, &Class, &Health, &Cooldowns, &Status, &Body, &Ammo)>(e)
            else {
                continue;
            };
            drive_foot(&env, rng, &mut assigned, brain, input, pos.0, body, team.0, class.0, hp, cd, st, ammo);
        }
        for (e, ve) in driving {
            let Ok(veh) = world.get::<&Vehicle>(ve).map(|v| *v) else { continue };
            let Ok(vpos) = world.get::<&Position>(ve).map(|p| p.0) else { continue };
            let Ok(vz) = world.get::<&Body>(ve).map(|b| b.z) else { continue };
            let Ok((brain, input, team)) = world.query_one_mut::<(&mut Brain, &mut Input, &Team)>(e) else { continue };
            drive_tank(&env, rng, &mut assigned, brain, input, &veh, vpos, vz, team.0, ve);
        }
    }
}

/// Pick the best post for this bot (distance, crowding, threat, stickiness). When `owned_only`
/// the bot is looking for somewhere to restock.
fn pick_goal(env: &Env, rng: &mut Rng, assigned: &mut [Vec<u32>; 2], brain: &mut Brain, pos: Vec2, team: u8, armored: bool, owned_only: bool) {
    let (ti, enemy) = (team as usize, 1 - team as usize);
    brain.goal_timer = rng.range(7.0, 14.0);
    let old = brain.goal;
    if let Some(g) = old {
        assigned[ti][g] = assigned[ti][g].saturating_sub(1);
    }
    let crowd = if armored { 5.0 } else { 14.0 };
    let mut best: Option<(usize, f32)> = None;
    for p in 0..env.posts.len() {
        let s = &env.posts[p];
        let mine = s.owner == Some(team);
        if owned_only && !mine {
            continue;
        }
        let mut dist = if armored { env.wide[p].dist_at(pos) } else { f32::INFINITY };
        if !dist.is_finite() {
            dist = env.fields[p].dist_at(pos);
        }
        if !dist.is_finite() {
            continue;
        }
        let secure = mine && s.control.abs() >= 0.99 && s.occupants[enemy] == 0;
        let threatened = mine && s.occupants[enemy] > 0;
        let mut cost = dist + rng.range(0.0, 20.0);
        if !owned_only {
            cost += assigned[ti][p] as f32 * crowd;
            if secure {
                cost += 70.0;
            }
            if threatened {
                cost -= 30.0;
            }
            if Some(p) == old && !secure {
                cost -= 25.0; // finish what you started
            }
        }
        if best.map_or(true, |(_, bc)| cost < bc) {
            best = Some((p, cost));
        }
    }
    if best.is_none() && owned_only {
        return pick_goal(env, rng, assigned, brain, pos, team, armored, false);
    }
    brain.goal = best.map(|b| b.0);
    if let Some(g) = brain.goal {
        assigned[ti][g] += 1;
    }
}

/// Turn the aim (yaw, pitch) toward a target point, limited by the bot's skill.
/// Returns the remaining yaw error.
fn aim_at(input: &mut Input, rng: &mut Rng, skill: f32, from: Vec3, to: Vec3, to_vel: Vec2, proj_speed: f32) -> f32 {
    let dist = from.xy().dist(to.xy());
    let lead = if proj_speed > 1.0 { dist / proj_speed } else { 0.0 };
    let aim_xy = to.xy() + to_vel * lead * (0.5 + 0.5 * skill);
    let jitter = (1.0 - skill) * 0.16;
    let want_yaw = (aim_xy - from.xy()).angle() + rng.bell() * jitter * 0.3125;
    let horiz = from.xy().dist(aim_xy).max(0.5);
    let want_pitch = (to.z - from.z).atan2(horiz) + rng.bell() * jitter * 0.2;
    let diff = angle_diff(input.aim, want_yaw);
    let max_turn = (4.0 + 8.0 * skill) * DT;
    input.aim = angle_diff(0.0, input.aim + diff.clamp(-max_turn, max_turn));
    input.pitch += (want_pitch - input.pitch).clamp(-max_turn, max_turn);
    diff
}

/// Is a teammate standing in (or about to step into) the line of fire from `from` to `to`?
/// `margin` widens the safety corridor (explosives want more room).
fn friend_in_line(env: &Env, team: u8, me: Vec2, from: Vec3, to: Vec3, margin: f32) -> bool {
    let d = to - from;
    let len = d.len();
    if len < 1.5 {
        return false;
    }
    let dir = d * (1.0 / len);
    env.units.iter().filter(|u| u.team == team && u.pos.dist(me) > 0.6).any(|u| {
        // where they will be a moment from now, as well as where they are
        [0.0f32, 0.25].iter().any(|&look| {
            let c = Vec3::from_xy(u.pos + u.vel * look, u.aim_z);
            let t = (c - from).dot(dir);
            t > 1.0 && t < len + 0.5 && (from + dir * t).dist(c) < margin + if u.vehicle { 1.0 } else { 0.0 }
        })
    })
}

/// Is any teammate within `radius` of `at` now, or about to be (where they are heading)?
fn friend_near(env: &Env, team: u8, me: Vec2, at: Vec2, radius: f32) -> bool {
    env.units.iter().any(|u| u.team == team && u.pos.dist(me) > 0.6 && (u.pos.dist(at) < radius || (u.pos + u.vel * 1.4).dist(at) < radius))
}

/// Direction (unit) a bot wants to dodge in, if something nasty is about to land on it.
fn incoming_threat(env: &Env, pos: Vec2) -> Option<Vec2> {
    // live grenades about to go off nearby
    let mut best: Option<(f32, Vec2)> = None;
    for &(gp, fuse) in env.grenades {
        let d = gp.dist(pos);
        if d < 6.5 && fuse < 1.9 && best.map_or(true, |(bd, _)| d < bd) {
            best = Some((d, (pos - gp).norm()));
        }
    }
    if let Some((_, dir)) = best {
        return Some(if dir.len_sq() > 0.01 { dir } else { Vec2::new(1.0, 0.0) });
    }
    // rockets / shells flying our way
    for &(rp, rv) in env.rockets {
        let to_me = pos - rp;
        let d = to_me.len();
        if d < 15.0 && d > 1.0 && rv.len() > 1.0 {
            let approach = rv.norm().dot(to_me.norm());
            let side = rv.norm().perp().dot(to_me);
            if approach > 0.85 && side.abs() < 2.4 {
                return Some(rv.norm().perp() * if side >= 0.0 { 1.0 } else { -1.0 });
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn drive_foot(
    env: &Env,
    rng: &mut Rng,
    assigned: &mut [Vec<u32>; 2],
    brain: &mut Brain,
    input: &mut Input,
    pos: Vec2,
    body: &Body,
    team: u8,
    class: ClassId,
    hp: &Health,
    cd: &Cooldowns,
    st: &Status,
    ammo: &Ammo,
) {
    let d = def(class);
    let w = &d.weapon;
    let melee = w.melee;
    let enemy = 1 - team;
    let eye = Vec3::from_xy(pos, body.z + EYE_HEIGHT);
    let rolling = st.roll > 0.0;
    let can_roll = cd.roll <= 0.0 && body.grounded && !rolling;

    brain.hurt = (brain.hurt - DT).max(0.0);
    if hp.cur < brain.last_hp - 0.01 {
        brain.hurt = 0.5;
    }
    brain.last_hp = hp.cur;
    brain.seen_age += DT;

    // ---- target selection (staggered ~3x per second)
    brain.think -= DT;
    let mut thinking = false;
    if brain.think <= 0.0 {
        thinking = true;
        brain.think = rng.range(0.25, 0.45);
        let sight = if class == ClassId::Scout { 40.0 } else { 26.0 };
        let mut best_inf: Option<(Entity, f32)> = None;
        let mut best_veh: Option<(Entity, f32)> = None;
        for u in env.units.iter().filter(|u| u.team != team) {
            let dist = pos.dist(u.pos);
            let reach = if u.cloaked { 6.0 } else { sight };
            if dist >= reach || !env.map.los3(eye, Vec3::from_xy(u.pos, u.aim_z)) {
                continue;
            }
            let slot = if u.vehicle { &mut best_veh } else { &mut best_inf };
            if slot.map_or(true, |(_, bd)| dist < bd) {
                *slot = Some((u.e, dist));
            }
        }
        let pick = match (best_inf, best_veh) {
            (_, Some(v)) if class == ClassId::Heavy => Some(v),
            (Some(i), _) => Some(i),
            (None, Some(v)) if v.1 < 22.0 => Some(v),
            _ => None,
        };
        let new_target = pick.map(|b| b.0);
        if new_target.is_some() && new_target != brain.target {
            brain.react = rng.range(0.25, 0.6) * (1.3 - brain.skill);
        }
        brain.target = new_target;
    }
    brain.react = (brain.react - DT).max(0.0);
    brain.burst -= DT;
    if brain.burst <= 0.0 {
        brain.bursting = !brain.bursting;
        brain.burst = if brain.bursting { rng.range(0.7, 1.6) } else { rng.range(0.3, 0.8) };
    }
    let target = brain.target.and_then(|t| env.units.iter().find(|u| u.e == t));
    if let Some(t) = target {
        brain.seen_pos = t.pos;
        brain.seen_age = 0.0;
    }

    // ---- ammo state
    let total_rounds = ammo.clip as f32 + ammo.reserve as f32;
    let max_rounds = (w.clip + w.reserve).max(1) as f32;
    let ammo_frac = if melee || w.clip == 0 { 1.0 } else { total_rounds / max_rounds };
    if thinking {
        if ammo_frac < 0.22 && (target.is_none() || pos.dist(target.map_or(pos, |t| t.pos)) > 14.0) {
            brain.resupply = true;
        } else if ammo_frac > 0.7 {
            brain.resupply = false;
        }
        // nearby packs we actually need (straight-line walk only)
        brain.pack = None;
        let need_hp = hp.cur < hp.max * 0.7;
        let need_ammo = ammo_frac < 0.5 || (class == ClassId::Soldier && ammo.grenades == 0);
        if need_hp || need_ammo {
            let mut best: Option<(f32, Vec2)> = None;
            for &(pp, kind) in env.packs {
                let wanted = (kind == PickupKind::Health && need_hp) || (kind == PickupKind::Ammo && need_ammo && !melee);
                let dist = pp.dist(pos);
                if wanted && dist < 16.0 && best.map_or(true, |(bd, _)| dist < bd) && env.map.clear_path(pos, pp, 0.45) {
                    best = Some((dist, pp));
                }
            }
            brain.pack = best.map(|b| b.1);
        }
    }

    // ---- goal selection
    brain.goal_timer -= DT;
    if brain.goal.is_none() || brain.goal_timer <= 0.0 {
        pick_goal(env, rng, assigned, brain, pos, team, false, brain.resupply);
    }

    // ---- steering
    let goal_pos = brain.goal.map(|g| env.map.posts[g].pos);
    let in_zone = goal_pos.map_or(false, |gp| pos.dist(gp) < POST_RADIUS * 0.7);
    let goal_secure = brain.goal.map_or(true, |g| {
        let s = &env.posts[g];
        s.owner == Some(team) && s.control.abs() >= 0.99
    });
    // while restocking, stand in the post until the bags are full
    let restocking = brain.resupply && in_zone;
    let hold = in_zone && (!goal_secure || restocking);
    let flow = match (brain.goal, goal_pos) {
        (Some(g), Some(gp)) => {
            if pos.dist(gp) < 14.0 && env.map.clear_path(pos, gp, 0.45) {
                (gp - pos).norm()
            } else {
                env.fields[g].next_dir(env.map, pos)
            }
        }
        _ => Vec2::ZERO,
    };

    brain.strafe_timer -= DT;
    if brain.strafe_timer <= 0.0 {
        // Hold a strafe side longer so movement looks deliberate, not twitchy.
        brain.strafe_timer = rng.range(2.2, 4.5);
        // Often keep the same side; only flip ~35% of the time.
        if rng.chance(0.35) {
            brain.strafe = -brain.strafe.signum() * 1.0;
            if brain.strafe.abs() < 0.5 {
                brain.strafe = if rng.chance(0.5) { 1.0 } else { -1.0 };
            }
        }
    }

    let mut mv = if hold { Vec2::ZERO } else { flow };
    let mut fire = false;
    let (mut ab1, mut ab2, mut jump, mut reload, mut roll) = (false, false, false, false, false);
    let ready1 = cd.ability <= 0.0 && !rolling;
    let ready2 = cd.ability2 <= 0.0 && !rolling;

    // ---- dodge: grenades underfoot, rockets inbound
    let threat = incoming_threat(env, pos);
    if let Some(dir) = threat {
        mv = dir; // at the very least, run away from it
        // Only roll away from close threats sometimes — running is usually enough.
        roll = can_roll && rng.chance(0.12);
    }
    // steer around enemy mines (ours never trigger for us)
    if let Some(&(m, _)) = env.mines.iter().filter(|(m, mt)| *mt != team && m.dist(pos) < 2.2).min_by(|a, b| a.0.dist(pos).total_cmp(&b.0.dist(pos))) {
        let away = (pos - m).norm();
        mv = (mv + away * 1.6).clamp_len(1.0);
    }
    let knight_push_threat = class == ClassId::Knight && threat.is_some() && ready1;

    // ---- grenade throw plan (Soldier only)
    if class == ClassId::Soldier && brain.throw_t > 0.0 {
        brain.throw_t -= DT;
        let at = Vec3::from_xy(brain.throw_at, body.z);
        let dist = pos.dist(brain.throw_at).clamp(4.0, 19.5);
        let theta = 0.5 * (dist * GRENADE_GRAVITY / (GRENADE_SPEED * GRENADE_SPEED)).clamp(0.0, 0.99).asin();
        let want_yaw = (brain.throw_at - pos).angle() + rng.bell() * 0.03;
        let diff = angle_diff(input.aim, want_yaw);
        let max_turn = (6.0 + 8.0 * brain.skill) * DT;
        input.aim = angle_diff(0.0, input.aim + diff.clamp(-max_turn, max_turn));
        let want_pitch = theta - GRENADE_LOFT;
        input.pitch += (want_pitch - input.pitch).clamp(-max_turn, max_turn);
        let _ = at;
        if diff.abs() < 0.06 && (want_pitch - input.pitch).abs() < 0.08 && ready1 && ammo.grenades > 0 {
            ab1 = true;
            brain.throw_t = 0.0;
        }
        mv = Vec2::ZERO;
    }

    if let Some(t) = target {
        let to = t.pos - pos;
        let dist = to.len();
        let tpoint = Vec3::from_xy(t.pos, t.aim_z);
        let planning_throw = brain.throw_t > 0.0;
        let diff = if planning_throw { 1.0 } else { aim_at(input, rng, brain.skill, eye, tpoint, t.vel, if melee { 1.0 } else { w.speed }) };
        let in_range = if melee { dist < w.range + 0.5 } else { dist <= w.range * 0.9 };
        let has_ammo = melee || w.clip == 0 || (ammo.clip > 0 && ammo.reload <= 0.0);
        let safe = if melee { true } else if w.splash > 0.0 { !friend_in_line(env, team, pos, eye, tpoint, 1.6) && !friend_near(env, team, pos, t.pos, w.splash + 0.8) } else { !friend_in_line(env, team, pos, eye, tpoint, 1.0) };
        fire = !planning_throw
            && brain.react <= 0.0
            && (brain.bursting || melee)
            && in_range
            && has_ammo
            && safe
            && diff.abs() < if melee { 0.5 } else { 0.2 + 0.2 * (1.0 - brain.skill) }
            && (melee || env.map.los3(eye, tpoint));

        let side = to.norm().perp() * brain.strafe;
        mv = if melee {
            // knights close the distance and stay on top of their target
            if dist > w.range * 0.8 {
                if env.map.clear_path(pos, t.pos, 0.45) {
                    to.norm()
                } else {
                    flow
                }
            } else {
                side * 0.25
            }
        } else if dist < 5.0 {
            -to.norm() * 0.7 + side * 0.3
        } else if hold {
            side * 0.15
        } else {
            match class {
                ClassId::Scout if in_range => Vec2::ZERO,
                ClassId::Heavy | ClassId::Warden if in_range && dist < 26.0 => flow * 0.45 + side * 0.2,
                _ if dist < 22.0 => flow * 0.7 + side * 0.35,
                _ => flow,
            }
        };
        if !planning_throw && threat.is_none() {
            jump = body.grounded && rng.chance(0.001);
        }

        // roll is rare: only under real threat or near death (was far too spammy)
        if can_roll && threat.is_none() && !melee {
            let away = -to.norm();
            let perp = to.norm().perp() * if rng.chance(0.5) { 1.0 } else { -1.0 };
            let dodge = if brain.hurt > 0.0 && hp.cur < hp.max * 0.4 && rng.chance(0.008) {
                Some(perp)
            } else if hp.cur < hp.max * 0.22 && dist < 12.0 && rng.chance(0.012) {
                Some(away)
            } else {
                None
            };
            if let Some(dir) = dodge {
                let dir = if env.map.clear_path(pos, pos + dir * 4.5, 0.45) { dir } else { -dir };
                if env.map.clear_path(pos, pos + dir * 4.5, 0.45) {
                    roll = true;
                    mv = dir;
                }
            }
        }

        // ---- class abilities in a fight
        match d.ability {
            Ability::Dash if ready1 && (8.0..22.0).contains(&dist) && rng.chance(0.012) => ab1 = true,
            Ability::Shield if ready1 && dist < 25.0 && hp.cur < hp.max * 0.9 && rng.chance(0.03) => ab1 = true,
            Ability::Overdrive if ready1 && dist < 28.0 && ammo.clip > 0 && rng.chance(0.04) => ab1 = true,
            Ability::Rally if ready1 && dist < 26.0 && rng.chance(0.05) => {
                let allies = env.units.iter().filter(|u| u.team == team && !u.vehicle && u.pos.dist(pos) < RALLY_RANGE).count();
                ab1 = allies >= 4;
            }
            Ability::ForcePull if ready1 && dist < 6.5 => {
                let crowd = env.units.iter().filter(|u| u.team != team && !u.vehicle && u.pos.dist(pos) < 7.0).count();
                ab1 = crowd >= 2 || hp.cur < hp.max * 0.5 || (brain.hurt > 0.0 && rng.chance(0.1));
            }
            _ => {}
        }
        if d.ability2 == Ability::ForceLeap && ready2 && (9.0..22.0).contains(&dist) && body.grounded && rng.chance(0.04) {
            ab2 = true;
            mv = to.norm();
        }
        if st.dash > 0.0 {
            mv = to.norm();
        }

        // ---- grenade decision: clusters, or just a good chance to flush someone out
        if class == ClassId::Soldier && brain.throw_t <= 0.0 && thinking && ready1 && ammo.grenades > 0 && body.grounded && (8.0..19.0).contains(&dist) {
            let cluster = env.units.iter().filter(|u| u.team != team && !u.vehicle && u.pos.dist(t.pos) < 4.5).count();
            if (cluster >= 2 || rng.chance(0.05)) && !friend_near(env, team, pos, t.pos, GRENADE_RADIUS + 1.0) {
                brain.throw_t = 1.2;
                brain.throw_at = t.pos;
            }
        }
    } else {
        if mv.len_sq() > 0.01 {
            let diff = angle_diff(input.aim, mv.angle());
            let max_turn = 6.0 * DT;
            input.aim = angle_diff(0.0, input.aim + diff.clamp(-max_turn, max_turn));
        }
        input.pitch *= 0.95;
        match d.ability {
            Ability::Cloak if ready1 && mv.len_sq() > 0.01 && rng.chance(0.004) => ab1 = true,
            Ability::Mine if ready1 && in_zone && rng.chance(0.02) => ab1 = true,
            Ability::Dash if st.dash > 0.0 => mv = flow,
            // sensor pulse: sweep for enemies when something unseen is hurting us, or now and then
            Ability::Sensor if ready1 && ((brain.hurt > 0.0 && rng.chance(0.3)) || rng.chance(0.004)) => ab1 = true,
            _ => {}
        }
        // flush out an enemy that just ducked behind cover with a grenade
        if class == ClassId::Soldier && thinking && brain.throw_t <= 0.0 && ready1 && ammo.grenades > 0 && body.grounded {
            let d_seen = pos.dist(brain.seen_pos);
            if brain.seen_age < 2.5 && (8.0..19.0).contains(&d_seen) && rng.chance(0.3) && !friend_near(env, team, pos, brain.seen_pos, GRENADE_RADIUS + 1.0) {
                brain.throw_t = 1.2;
                brain.throw_at = brain.seen_pos;
            }
            // or at a post full of enemies
            if let Some(g) = brain.goal {
                let gp = env.map.posts[g].pos;
                if env.posts[g].occupants[enemy as usize] >= 2 && (9.0..19.0).contains(&pos.dist(gp)) && rng.chance(0.3) && !friend_near(env, team, pos, gp, GRENADE_RADIUS + 1.0) {
                    brain.throw_t = 1.2;
                    brain.throw_at = gp;
                }
            }
        }
        if d.ability2 == Ability::ForceLeap && ready2 && body.grounded && mv.len_sq() > 0.01 && rng.chance(0.002) {
            ab2 = true; // leap along the route
        }
    }
    if knight_push_threat {
        ab1 = true; // push the incoming grenade/rocket back at its sender
    }

    // ---- pick up a nearby pack unless someone is shooting at us
    if let Some(pp) = brain.pack {
        if target.map_or(true, |t| pos.dist(t.pos) > 9.0) && !rolling {
            if pp.dist(pos) < 0.7 {
                brain.pack = None;
            } else {
                mv = (pp - pos).norm();
            }
        }
    }

    // ---- reload at sensible moments (never mid-roll; not while an enemy is in sights unless empty)
    if !melee && w.clip > 0 && ammo.reload <= 0.0 && ammo.clip < w.clip && ammo.reserve > 0 && !rolling && !roll {
        let calm = target.is_none() && brain.seen_age > 1.5;
        if ammo.clip == 0 || (calm && (ammo.clip as f32) < w.clip as f32 * 0.4) {
            reload = true;
        }
    }

    // ---- anti-stuck: if we barely moved for a second while trying to, wiggle free
    brain.stuck_check -= DT;
    if brain.stuck_check <= 0.0 {
        brain.stuck_check = 1.0;
        if pos.dist(brain.last_pos) < 0.3 && mv.len() > 0.5 && !hold {
            brain.unstuck = 0.8;
            brain.unstuck_dir = Vec2::from_angle(rng.range(0.0, std::f32::consts::TAU));
        }
        brain.last_pos = pos;
    }
    if brain.unstuck > 0.0 && !roll {
        brain.unstuck -= DT;
        mv = brain.unstuck_dir;
    }

    // Smooth steering so bots do not twitch left/right every few frames.
    let desired = mv.clamp_len(1.0);
    let smoothed = if desired.len_sq() < 0.0001 {
        brain.prev_mv * 0.7
    } else if brain.prev_mv.len_sq() < 0.0001 {
        desired
    } else {
        brain.prev_mv * 0.55 + desired * 0.45
    };
    brain.prev_mv = smoothed.clamp_len(1.0);
    input.move_dir = brain.prev_mv;
    input.fire = fire;
    input.ability = ab1;
    input.ability2 = ab2;
    input.jump = jump;
    input.roll = roll;
    input.reload = reload;
    input.interact = false;
}

/// A bot at the controls of a hover tank.
#[allow(clippy::too_many_arguments)]
fn drive_tank(env: &Env, rng: &mut Rng, assigned: &mut [Vec<u32>; 2], brain: &mut Brain, input: &mut Input, veh: &Vehicle, vpos: Vec2, vz: f32, team: u8, me: Entity) {
    let d = HOVER_TANK;
    let gun = Vec3::from_xy(vpos, vz + d.hover + 1.5);

    // ---- targets (long sight; tanks fear nothing)
    brain.think -= DT;
    if brain.think <= 0.0 {
        brain.think = rng.range(0.25, 0.45);
        let mut best: Option<(Entity, f32)> = None;
        for u in env.units.iter().filter(|u| u.team != team && u.e != me) {
            let dist = vpos.dist(u.pos);
            let score = if u.vehicle { dist * 0.6 } else { dist };
            if dist < 48.0 && best.map_or(true, |(_, bs)| score < bs) && env.map.los3(gun, Vec3::from_xy(u.pos, u.aim_z)) {
                best = Some((u.e, score));
            }
        }
        let new_target = best.map(|b| b.0);
        if new_target.is_some() && new_target != brain.target {
            brain.react = rng.range(0.2, 0.5) * (1.3 - brain.skill);
        }
        brain.target = new_target;
    }
    brain.react = (brain.react - DT).max(0.0);

    // ---- goal
    brain.goal_timer -= DT;
    if brain.goal.is_none() || brain.goal_timer <= 0.0 {
        pick_goal(env, rng, assigned, brain, vpos, team, true, false);
    }

    // ---- gunnery (never through our own infantry or tanks)
    let target = brain.target.and_then(|t| env.units.iter().find(|u| u.e == t));
    let mut fire = false;
    if let Some(t) = target {
        let tp = Vec3::from_xy(t.pos, t.aim_z);
        let diff = aim_at(input, rng, brain.skill, gun, tp, t.vel, d.weapon.speed);
        fire = brain.react <= 0.0
            && vpos.dist(t.pos) < d.weapon.range * 0.9
            && diff.abs() < 0.1
            && env.map.los3(gun, tp)
            && !friend_in_line(env, team, vpos, gun, tp, 1.6)
            && !friend_near(env, team, vpos, t.pos, d.weapon.splash + 0.8);
    } else {
        let diff = angle_diff(input.aim, veh.heading);
        input.aim = angle_diff(0.0, input.aim + diff.clamp(-0.05, 0.05));
        input.pitch *= 0.95;
    }

    // ---- driving
    let goal_pos = brain.goal.map(|g| env.map.posts[g].pos);
    let dist_goal = goal_pos.map_or(0.0, |gp| vpos.dist(gp));
    let desired = match (brain.goal, goal_pos) {
        (Some(g), Some(gp)) => {
            if dist_goal < 10.0 && env.map.clear_path(vpos, gp, d.radius + 0.1) {
                (gp - vpos).norm()
            } else {
                let w = env.wide[g].next_dir(env.map, vpos);
                if w.len_sq() > 0.0 {
                    w
                } else {
                    env.fields[g].next_dir(env.map, vpos)
                }
            }
        }
        _ => Vec2::ZERO,
    };
    let (mut steer, mut throttle) = (0.0, 0.0);
    if desired.len_sq() > 0.0 && dist_goal > 3.5 {
        let err = angle_diff(veh.heading, desired.angle());
        steer = (err * 2.5).clamp(-1.0, 1.0);
        throttle = (1.0 - (err.abs() / 1.3).min(1.0)).max(0.0);
    }

    brain.stuck_check -= DT;
    if brain.stuck_check <= 0.0 {
        brain.stuck_check = 1.5;
        if vpos.dist(brain.last_pos) < 0.8 && throttle > 0.5 {
            brain.unstuck = 1.2;
            brain.unstuck_dir = Vec2::new(if rng.chance(0.5) { 1.0 } else { -1.0 }, 0.0);
        }
        brain.last_pos = vpos;
    }
    if brain.unstuck > 0.0 {
        brain.unstuck -= DT;
        throttle = -1.0;
        steer = brain.unstuck_dir.x;
    }

    input.throttle = throttle;
    input.steer = steer;
    input.fire = fire;
    input.move_dir = Vec2::ZERO;
    input.ability = false;
    input.ability2 = false;
    input.jump = false;
    input.roll = false;
    input.reload = false;
    input.interact = false;
}
