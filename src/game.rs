//! The simulation. `Game::step()` advances the world by exactly `DT` seconds and is fully
//! deterministic for a given `Config::seed` (no wall-clock time, no global RNG).
//!
//! The world is 2.5D: units move on a 2D tile grid, but have a height (terrain following,
//! jumping, hopping onto crates), aim with yaw *and* pitch, and shoot bolts that travel in 3D
//! and are stopped by walls, crates and terrain at their actual height.
//!
//! System order per tick:
//!   ai -> respawn -> pads -> interact -> control -> vehicles -> movement ->
//!   projectiles -> mines -> conquest -> rules
//! Bots and the human both drive units through the same `Input` component.

use hecs::{Entity, World};

use crate::classes::*;
use crate::components::*;
use crate::tuning::Tuning;
use crate::map::{FlowField, Map, POST_RADIUS};
use crate::math::{angle_diff, Vec2, Vec3};
use crate::rng::Rng;

/// Fixed simulation step (60 Hz). Renderers interpolate/run at their own rate.
pub const DT: f32 = 1.0 / 60.0;
pub const UNIT_RADIUS: f32 = 0.4;
pub const UNIT_HEIGHT: f32 = 1.8;
pub const EYE_HEIGHT: f32 = 1.65;
/// Height bots aim at and explosions measure to.
pub const CHEST_HEIGHT: f32 = 1.0;
pub const GRAVITY: f32 = 20.0;
pub const JUMP_SPEED: f32 = 6.5;
pub const HEADSHOT_HEIGHT: f32 = 1.45;
pub const HEADSHOT_MULT: f32 = 2.5;
pub const PICKUP_TTL: f32 = 40.0;
pub const PICKUP_RADIUS: f32 = 1.1;
pub const HEALTH_PACK_HP: f32 = 45.0;
pub const DROP_HEALTH_CHANCE: f32 = 0.30;
pub const DROP_AMMO_CHANCE: f32 = 0.35;
pub const MAX_PICKUPS: usize = 160;
pub const RESPAWN_DELAY: f32 = 5.0;
pub const MINE_ARM_TIME: f32 = 1.0;
pub const MINE_TRIGGER: f32 = 1.3;
pub const MINE_DAMAGE: f32 = 90.0;
pub const MINE_SPLASH: f32 = 3.5;
/// Global tuning knob: multiplies all weapon, rocket and mine damage. Class tables list
/// nominal damage; this sets how many hits a 100 HP unit really takes.
pub const DAMAGE_SCALE: f32 = 0.5;
/// Conquest bleed: holding a majority of posts drains the enemy's tickets, at
/// `BLEED_RATE` tickets/second per post held beyond (majority - 1).
pub const BLEED_RATE: f32 = 0.1;
pub const KILL_POINTS: u32 = 5;
pub const VEHICLE_KILL_POINTS: u32 = 10;
pub const CAPTURE_POINTS: u32 = 10;
/// Capture progress per second per net unit in the zone (net capped at 4).
pub const CAPTURE_RATE: f32 = 0.08;
/// Seconds an owned, empty pad takes to build a vehicle.
pub const VEHICLE_BUILD_TIME: f32 = 12.0;
/// Chance a freshly spawned bot hops into a free friendly vehicle nearby.
pub const BOT_BOARD_CHANCE: f32 = 0.5;

pub const DEFAULT_MAP: &str = include_str!("../assets/maps/dune_crossing.txt");
pub const BASIN_MAP: &str = include_str!("../assets/maps/grand_basin.txt");

/// Built-in maps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapId {
    /// Small 97x65 arena with five posts: quick matches and fast tests.
    Dune,
    /// Big 241x161 hills map with nine posts, mesas and room for 256 players.
    Basin,
}

impl MapId {
    pub fn source(self) -> &'static str {
        match self {
            MapId::Dune => DEFAULT_MAP,
            MapId::Basin => BASIN_MAP,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub seed: u64,
    /// Units per team, including the human if `with_player` (who takes slot 0 of team 0).
    pub bots_per_team: usize,
    pub with_player: bool,
    /// Reinforcement tickets per team. Each death costs its team one ticket.
    pub tickets: i32,
    /// Seconds a team must hold *every* post to win by domination.
    pub domination_secs: f32,
    /// Match length cap in seconds; the side with more tickets wins.
    pub time_limit: f32,
    /// Build hover tanks at command-post pads.
    pub vehicles: bool,
    /// Bolts, shells, grenades, mines and swords hurt teammates (and yourself, for blasts).
    pub friendly_fire: bool,
    /// Dead units sometimes drop health and ammo packs.
    pub drops: bool,
    pub map: MapId,
    /// At most this many vehicle pads are active (scale vehicles to the player count).
    pub max_pads: usize,
    /// All tunable gameplay numbers.
    pub tuning: Tuning,
}

impl Config {
    /// A big match on the Grand Basin: `players` in total (2..=256), split into two teams,
    /// with tickets and vehicle numbers scaled to match.
    pub fn basin(players: usize) -> Config {
        let players = players.clamp(2, 256);
        Config {
            map: MapId::Basin,
            bots_per_team: players / 2,
            // deaths per minute grow roughly as players^1.4 on this map; aim for ~15 minute matches
            tickets: ((1.1 * (players as f32).powf(1.4)) as i32).max(250),
            max_pads: (players / 8).clamp(2, 18),
            time_limit: 2400.0,
            ..Config::default()
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config { seed: 1, bots_per_team: 12, with_player: false, tickets: 400, domination_secs: 30.0, time_limit: 1200.0, vehicles: true, friendly_fire: true, drops: true, map: MapId::Dune, max_pads: usize::MAX, tuning: Tuning::default() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndReason {
    TicketsDepleted,
    Domination,
    TimeLimit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// `None` = draw.
    pub winner: Option<u8>,
    pub reason: EndReason,
}

#[derive(Clone, Debug)]
pub enum Event {
    Kill { killer: Option<Entity>, victim: Entity, weapon: &'static str, friendly: bool },
    /// A sound-worthy moment at a world position (shots, reloads, rolls, ...).
    Sfx { kind: Sfx, pos: Vec3 },
    PickedUp { unit: Entity, kind: PickupKind },
    /// Any damage dealt to a unit (for hit markers and damage indicators).
    Damage { source: Option<Entity>, target: Entity, amount: f32, headshot: bool },
    Explosion { pos: Vec3, radius: f32 },
    VehicleDestroyed { vehicle: Entity, killer: Option<Entity> },
    PostCaptured { post: usize, team: u8 },
    PostNeutralized { post: usize, previous: u8 },
    /// Player just crossed the Force unlock threshold (offer a swap).
    ForceReady { unit: Entity },
    /// Unit changed class at a base (or accepted Force).
    ClassChanged { unit: Entity, class: ClassId },
    MatchEnded(Outcome),
}

/// Sound-worthy moments, emitted by the simulation and turned into audio by the frontend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sfx {
    /// A gun going off (weapon name picks the sound).
    Shot(&'static str),
    DryFire,
    ReloadStart,
    ReloadDone,
    Roll,
    Jump,
    GrenadeThrow,
    GrenadeBounce,
    MineDrop,
    Dash,
    Shield,
    Cloak,
    Overdrive,
    Sensor,
    Rally,
    ForcePush,
    ForceLeap,
    SwordSwing,
    SwordHit,
    Deflect,
    PickupHealth,
    PickupAmmo,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PostState {
    /// -1.0 = fully Concord (team 0), +1.0 = fully Syndicate (team 1), 0 = neutral.
    pub control: f32,
    pub owner: Option<u8>,
    /// Alive units of each team currently inside the capture zone.
    pub occupants: [u32; 2],
}

/// A vehicle pad beside a command post. Builds a tank for whoever owns the post.
#[derive(Clone, Debug)]
pub struct Pad {
    pub post: usize,
    pub pos: Vec2,
    pub heading: f32,
    pub vehicle: Option<Entity>,
    pub timer: f32,
}

pub struct Game {
    pub world: World,
    pub map: Map,
    pub posts: Vec<PostState>,
    pub pads: Vec<Pad>,
    pub tickets: [i32; 2],
    pub time: f32,
    pub tick: u64,
    pub config: Config,
    pub outcome: Option<Outcome>,
    pub events: Vec<Event>,
    pub player: Option<Entity>,
    /// (team, seconds held) while one team owns every post.
    pub domination: Option<(u8, f32)>,
    pub(crate) fields: Vec<FlowField>,
    pub(crate) wide_fields: Vec<FlowField>,
    pub(crate) rng: Rng,
    bleed: [f32; 2],
}

pub(crate) struct UnitSnap {
    pub e: Entity,
    pub pos: Vec2,
    pub z: f32,
    pub team: u8,
    /// Hit-box height (shorter while rolling).
    pub h: f32,
    pub knight: bool,
    pub swinging: bool,
    pub blocking: bool,
    pub facing: f32,
}

pub(crate) struct VehSnap {
    pub e: Entity,
    pub pos: Vec2,
    pub z: f32,
    pub team: u8,
    pub driver: Option<Entity>,
}

/// Everything the per-unit control loop wants to happen after the ECS borrow ends.
#[derive(Default)]
struct Outputs {
    shots: Vec<(Vec3, Vec3, Projectile)>,
    mines: Vec<(Vec2, f32, Mine)>,
    grenades: Vec<(Vec3, Vec3, Grenade)>,
    /// attacker, position, yaw, feet z, team, reach, damage
    melee: Vec<(Entity, Vec2, f32, f32, u8, f32, f32)>,
    /// pusher, position, yaw, feet z, team
    pushes: Vec<(Entity, Vec2, f32, f32, u8)>,
    rallies: Vec<(Vec2, u8)>,
    sensors: Vec<(Vec2, u8, Entity)>,
    sfx: Vec<(Sfx, Vec3)>,
}

struct Actor<'a> {
    e: Entity,
    pos: Vec2,
    aim: f32,
    pitch: f32,
    mv: Vec2,
    team: u8,
    body: &'a mut Body,
    st: &'a mut Status,
    ammo: &'a mut Ammo,
}

/// Fire a class ability. Returns false (no cooldown spent) if it could not be used.
fn use_ability(ab: Ability, a: &mut Actor, out: &mut Outputs, mines: &mut std::collections::HashMap<Entity, usize>, tun: &crate::tuning::Tuning) -> bool {
    let here = Vec3::from_xy(a.pos, a.body.z);
    match ab {
        Ability::None => false,
        Ability::Mine => {
            let n = mines.entry(a.e).or_insert(0);
            if *n < tun.max_mines && a.body.grounded {
                *n += 1;
                out.mines.push((a.pos, a.body.z, Mine { owner: a.e, team: a.team, arm: tun.mine_arm_time }));
                out.sfx.push((Sfx::MineDrop, here));
                true
            } else {
                false
            }
        }
        Ability::Dash => {
            a.st.dash = tun.dash_time;
            out.sfx.push((Sfx::Dash, here));
            true
        }
        Ability::Shield => {
            a.st.shield = tun.shield_time;
            out.sfx.push((Sfx::Shield, here));
            true
        }
        Ability::Cloak => {
            a.st.cloak = tun.cloak_time;
            out.sfx.push((Sfx::Cloak, here));
            true
        }
        Ability::Grenade => {
            if a.ammo.grenades == 0 {
                return false;
            }
            a.ammo.grenades -= 1;
            let dir = Vec3::from_angles(a.aim, a.pitch + tun.grenade_loft);
            let start = Vec3::from_xy(a.pos, a.body.z + tun.eye_height) + dir * 0.6;
            out.grenades.push((start, dir * tun.grenade_speed, Grenade { owner: a.e, team: a.team, fuse: tun.grenade_fuse }));
            out.sfx.push((Sfx::GrenadeThrow, here));
            true
        }
        Ability::Overdrive => {
            a.st.overdrive = tun.overdrive_time;
            out.sfx.push((Sfx::Overdrive, here));
            true
        }
        Ability::Sensor => {
            out.sensors.push((a.pos, a.team, a.e));
            out.sfx.push((Sfx::Sensor, here));
            true
        }
        Ability::Rally => {
            out.rallies.push((a.pos, a.team));
            a.st.rally = tun.rally_time;
            out.sfx.push((Sfx::Rally, here));
            true
        }
        Ability::ForcePull => {
            out.pushes.push((a.e, a.pos, a.aim, a.body.z, a.team));
            out.sfx.push((Sfx::ForcePush, here));
            true
        }
        Ability::ForceLeap => {
            if !a.body.grounded {
                return false;
            }
            a.body.vz = tun.force_leap_vz;
            a.body.grounded = false;
            let dir = if a.mv.len_sq() > 0.01 { a.mv.norm() } else { Vec2::from_angle(a.aim) };
            a.st.impulse = dir * tun.force_leap_speed;
            out.sfx.push((Sfx::ForceLeap, here));
            true
        }
    }
}

/// (target, damage, source, weapon, headshot)
type DamageList = Vec<(Entity, f32, Option<Entity>, &'static str, bool)>;
/// (vehicle, damage, source)
type VehDamageList = Vec<(Entity, f32, Option<Entity>)>;

#[derive(Clone, Copy)]
enum Target {
    Unit(Entity, bool),
    Vehicle(Entity),
}

impl Game {
    pub fn new(config: Config) -> Game {
        let map = Map::parse(config.map.source()).expect("bundled map is valid");
        Game::with_map(map, config)
    }

    pub fn with_map(map: Map, config: Config) -> Game {
        let fields = map.posts.iter().map(|p| map.flow_field(p.pos)).collect();
        let wide_fields = map.posts.iter().map(|p| map.flow_field_margin(p.pos, 1)).collect();
        let posts = map
            .posts
            .iter()
            .map(|p| PostState {
                control: match p.initial_owner {
                    Some(0) => -1.0,
                    Some(_) => 1.0,
                    None => 0.0,
                },
                owner: p.initial_owner,
                occupants: [0, 0],
            })
            .collect();
        let centre = Vec2::new(map.w as f32, map.h as f32) * 0.5;
        // Pads: the first pad of every post, then the second pad of every post, ... so that
        // `max_pads` enables a sensible spread of vehicles.
        let mut pads: Vec<Pad> = Vec::new();
        for k in 0..map.pads_per_post.max(1) {
            for (i, p) in map.posts.iter().enumerate() {
                // Search outward from the direction of the map centre so both bases get the same
                // (mirrored) pad placement on a point-symmetric map.
                let toward_centre = (centre - p.pos).angle();
                let mut pos = p.pos;
                'search: for ring in [3.5f32, 4.0, 3.0, 4.5, 5.0] {
                    for j in 0..24 {
                        let c = p.pos + Vec2::from_angle(toward_centre + k as f32 * 1.9 + j as f32 * std::f32::consts::TAU / 24.0) * ring;
                        if !map.circle_blocked(c, 2.0) && pads.iter().all(|q| q.pos.dist(c) >= 5.0) {
                            pos = c;
                            break 'search;
                        }
                    }
                }
                pads.push(Pad { post: i, pos, heading: (centre - pos).angle(), vehicle: None, timer: if p.initial_owner.is_some() { config.tuning.vehicle_build_time } else { 0.0 } });
            }
        }
        let mut g = Game {
            world: World::new(),
            map,
            posts,
            pads,
            tickets: [config.tickets; 2],
            time: 0.0,
            tick: 0,
            rng: Rng::new(config.seed),
            outcome: None,
            events: Vec::new(),
            player: None,
            domination: None,
            fields,
            wide_fields,
            bleed: [0.0; 2],
            config,
        };
        for team in 0..2u8 {
            for i in 0..g.config.bots_per_team {
                let is_player = g.config.with_player && team == 0 && i == 0;
                let e = g.spawn_combatant(team, i, is_player);
                if is_player {
                    g.player = Some(e);
                }
            }
        }
        g
    }

    fn spawn_combatant(&mut self, team: u8, idx: usize, is_player: bool) -> Entity {
        let class = roster(team)[self.rng.below(4)];
        let d = def(class);
        let hp0 = self.config.tuning.class_health(class);
        let name = if is_player { "YOU".to_string() } else { format!("{}-{:02}", TEAM_TAGS[team as usize], idx + 1) };
        let e = self.world.spawn((
            Position(Vec2::ZERO),
            Velocity(Vec2::ZERO),
            Facing(0.0),
            Pitch(0.0),
            Body { z: 0.0, vz: 0.0, grounded: true },
            Team(team),
            Health { cur: hp0, max: hp0 },
            Class(class),
            Loadout { next: class },
            Life::Dead { timer: 0.0 },
            Cooldowns::default(),
            Status::default(),
            Score::default(),
            Input::default(),
            Callsign(name),
        ));
        self.world.insert_one(e, Ammo { clip: d.weapon.clip, reserve: d.weapon.reserve, reload: 0.0, grenades: d.grenades, supply: 0.0 }).expect("fresh entity");
        if is_player {
            self.world.insert_one(e, Player).expect("fresh entity");
        } else {
            let brain = Brain {
                goal: None,
                target: None,
                think: self.rng.range(0.0, 0.4),
                goal_timer: 0.0,
                strafe: 1.0,
                strafe_timer: 0.0,
                skill: self.rng.range(0.45, 0.85),
                react: 0.0,
                bursting: true,
                burst: 1.0,
                stuck_check: 1.0,
                last_pos: Vec2::ZERO,
                unstuck: 0.0,
                unstuck_dir: Vec2::ZERO,
                last_hp: hp0,
                hurt: 0.0,
                seen_pos: Vec2::ZERO,
                seen_age: 99.0,
                throw_t: 0.0,
                throw_at: Vec2::ZERO,
                resupply: false,
                pack: None,
                prev_mv: Vec2::ZERO,
            };
            self.world.insert_one(e, brain).expect("fresh entity");
        }
        e
    }

    /// Advance one fixed tick. No-op once the match has ended.
    pub fn step(&mut self) {
        if self.outcome.is_some() {
            return;
        }
        self.time += DT;
        self.tick += 1;
        self.ai_system();
        self.respawn_system();
        self.pad_system();
        self.interact_system();
        self.control_system();
        self.vehicle_system();
        self.grenade_system();
        self.movement_system();
        self.projectile_system();
        self.mine_system();
        self.pickup_system();
        self.supply_system();
        self.conquest_system();
        self.rules_system();
    }

    // ---------------------------------------------------------------- public helpers

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Cosmetic events are dropped if nobody is draining the queue (headless benchmarks).
    fn push_cosmetic(&mut self, e: Event) {
        if self.events.len() < 4096 {
            self.events.push(e);
        }
    }

    pub fn callsign(&self, e: Entity) -> String {
        self.world.get::<&Callsign>(e).map(|c| c.0.clone()).unwrap_or_else(|_| "?".into())
    }

    pub fn team_of(&self, e: Entity) -> Option<u8> {
        self.world.get::<&Team>(e).ok().map(|t| t.0)
    }

    /// Units that are on foot or driving.
    pub fn alive_count(&self, team: u8) -> usize {
        self.world.query::<(&Team, &Life)>().iter().filter(|(_, (t, l))| t.0 == team && !matches!(l, Life::Dead { .. })).count()
    }

    /// World-space eye position of a unit (on foot) - also used for the first-person camera.
    pub fn eye_of(&self, e: Entity) -> Option<Vec3> {
        let p = self.world.get::<&Position>(e).ok()?;
        let b = self.world.get::<&Body>(e).ok()?;
        let rolling = self.world.get::<&Status>(e).map_or(false, |s| s.roll > 0.0);
        Some(Vec3::from_xy(p.0, b.z + if rolling { self.config.tuning.roll_eye_height } else { self.config.tuning.eye_height }))
    }

    /// Feed the human's input for the next tick.
    pub fn set_player_input(&mut self, input: Input) {
        if let Some(p) = self.player {
            self.set_input(p, input);
        }
    }

    /// Drive any unit directly (scripted scenarios and tests). Bots overwrite this every tick.
    pub fn set_input(&mut self, e: Entity, input: Input) {
        if let Ok(mut i) = self.world.get::<&mut Input>(e) {
            *i = input;
        }
    }

    /// Choose the human's class for their next spawn (ignored if locked or not on their roster).
    pub fn set_player_class(&mut self, class: ClassId) -> bool {
        let Some(p) = self.player else { return false };
        let Ok((lo, sc, team)) = self.world.query_one_mut::<(&mut Loadout, &Score, &Team)>(p) else { return false };
        let need = self.config.tuning.class_unlock(class);
        let ok = roster(team.0).contains(&class)
            && if def(class).force { sc.force_points >= need } else { sc.points >= need };
        if ok {
            lo.next = class;
            true
        } else {
            false
        }
    }

    pub fn vehicle_of(&self, unit: Entity) -> Option<Entity> {
        match self.world.get::<&Life>(unit).ok().map(|l| *l) {
            Some(Life::Seated { vehicle }) => Some(vehicle),
            _ => None,
        }
    }

    // ---------------------------------------------------------------- vehicles & interaction

    fn spawn_vehicle(&mut self, pad: usize, team: u8) -> Entity {
        let p = &self.pads[pad];
        let (pos, heading) = (p.pos, p.heading);
        let z = self.map.terrain_at(pos);
        self.world.spawn((
            Position(pos),
            Body { z, vz: 0.0, grounded: true },
            Vehicle {
                team,
                hp: self.config.tuning.tank_health,
                max_hp: self.config.tuning.tank_health,
                heading,
                speed: 0.0,
                turret_yaw: heading,
                turret_pitch: 0.0,
                cooldown: 0.0,
                driver: None,
                wreck: 0.0,
                pad,
            },
        ))
    }

    fn pad_system(&mut self) {
        if !self.config.vehicles {
            return;
        }
        for i in 0..self.pads.len().min(self.config.max_pads) {
            let owner = self.posts[self.pads[i].post].owner;
            match self.pads[i].vehicle {
                None => match owner {
                    Some(t) => {
                        self.pads[i].timer += DT;
                        if self.pads[i].timer >= self.config.tuning.vehicle_build_time {
                            let e = self.spawn_vehicle(i, t);
                            self.pads[i].vehicle = Some(e);
                            self.pads[i].timer = 0.0;
                        }
                    }
                    None => self.pads[i].timer = 0.0,
                },
                Some(e) => {
                    let (hp, wreck) = self.world.get::<&Vehicle>(e).map(|v| (v.hp, v.wreck)).unwrap_or((1.0, 0.0));
                    if hp <= 0.0 && wreck <= 0.0 {
                        if let Some(t) = owner {
                            let (pos, heading) = (self.pads[i].pos, self.pads[i].heading);
                            let z = self.map.terrain_at(pos);
                            if let Ok((v, p, b)) = self.world.query_one_mut::<(&mut Vehicle, &mut Position, &mut Body)>(e) {
                                *v = Vehicle { team: t, hp: v.max_hp, heading, speed: 0.0, turret_yaw: heading, turret_pitch: 0.0, cooldown: 0.0, driver: None, wreck: 0.0, ..*v };
                                p.0 = pos;
                                b.z = z;
                            }
                        }
                    }
                }
            }
        }
    }

    fn vehicle_snapshot(&self) -> Vec<VehSnap> {
        self.world.query::<(&Position, &Body, &Vehicle)>().iter().filter(|(_, (_, _, v))| v.hp > 0.0).map(|(e, (p, b, v))| VehSnap { e, pos: p.0, z: b.z, team: v.team, driver: v.driver }).collect()
    }

    /// Enter / leave vehicles, or swap class at an owned post, on the rising edge of `Input::interact`.
    fn interact_system(&mut self) {
        let mut actions: Vec<(Entity, bool)> = Vec::new();
        for (e, (input, cd, life)) in self.world.query_mut::<(&Input, &mut Cooldowns, &Life)>() {
            let edge = input.interact && !cd.use_latch;
            cd.use_latch = input.interact;
            if edge {
                match life {
                    Life::Seated { .. } => actions.push((e, true)),
                    Life::Alive => actions.push((e, false)),
                    Life::Dead { .. } => {}
                }
            }
        }
        for (e, exit) in actions {
            if exit {
                self.exit_vehicle(e);
            } else if self.try_board(e, 3.0, false) {
                // boarded a nearby vehicle
            } else {
                // At an ally post: apply pending class change (keys 1-7 set Loadout.next).
                let _ = self.try_class_swap_at_base(e);
            }
        }
    }

    /// If the unit is alive in an owned post and has a different unlocked class queued, swap now.
    pub fn try_class_swap_at_base(&mut self, unit: Entity) -> bool {
        let Ok((pos, team, life, class, lo, score)) =
            self.world.query_one_mut::<(&Position, &Team, &Life, &Class, &Loadout, &Score)>(unit)
                .map(|(p, t, l, c, lo, s)| (p.0, t.0, *l, c.0, lo.next, *s))
        else {
            return false;
        };
        if !matches!(life, Life::Alive) {
            return false;
        }
        if class == lo {
            return false;
        }
        let need = self.config.tuning.class_unlock(lo);
        let ok = roster(team).contains(&lo)
            && if def(lo).force {
                score.force_points >= need
            } else {
                score.points >= need
            };
        if !ok {
            return false;
        }
        let at_base = self.posts.iter().enumerate().any(|(i, p)| {
            p.owner == Some(team) && pos.dist(self.map.posts[i].pos) < POST_RADIUS
        });
        if !at_base {
            return false;
        }
        self.apply_class_now(unit, lo);
        true
    }

    /// Instantly become `class` (health/ammo refresh). Used for base swaps and Force accept.
    pub fn apply_class_now(&mut self, unit: Entity, class: ClassId) {
        let d = def(class);
        let hp0 = self.config.tuning.class_health(class);
        if let Ok((c, hp, lo, ammo, cd, st)) = self.world.query_one_mut::<(
            &mut Class,
            &mut Health,
            &mut Loadout,
            &mut Ammo,
            &mut Cooldowns,
            &mut Status,
        )>(unit)
        {
            c.0 = class;
            lo.next = class;
            *hp = Health { cur: hp0, max: hp0 };
            *ammo = Ammo {
                clip: d.weapon.clip,
                reserve: d.weapon.reserve,
                reload: 0.0,
                grenades: d.grenades,
                supply: 0.0,
            };
            *cd = Cooldowns::default();
            *st = Status::default();
        }
        self.events.push(Event::ClassChanged { unit, class });
    }

    /// Accept Force class: queue Knight and immediately respawn at the nearest owned post.
    pub fn accept_force_class(&mut self, unit: Entity) -> bool {
        let Ok((team, score, life)) = self.world
            .query_one_mut::<(&Team, &Score, &Life)>(unit)
            .map(|(t, s, l)| (t.0, *s, *l))
        else {
            return false;
        };
        let need = self.config.tuning.knight_unlock;
        if score.force_points < need {
            return false;
        }
        if let Ok(mut lo) = self.world.get::<&mut Loadout>(unit) {
            lo.next = ClassId::Knight;
        }
        // Prefer nearest owned post for the coming respawn.
        if let Ok(pos) = self.world.get::<&Position>(unit) {
            let mut best: Option<(usize, f32)> = None;
            for (i, p) in self.posts.iter().enumerate() {
                if p.owner == Some(team) {
                    let d = pos.0.dist(self.map.posts[i].pos);
                    if best.map_or(true, |(_, bd)| d < bd) {
                        best = Some((i, d));
                    }
                }
            }
            if let Some((i, _)) = best {
                if let Ok(mut input) = self.world.get::<&mut Input>(unit) {
                    input.spawn_post = Some(i);
                }
            }
        }
        // Leave vehicle if needed, then force a zero-timer death so respawn_system places them as Knight.
        if matches!(life, Life::Seated { .. }) {
            self.exit_vehicle(unit);
        }
        if let Ok(mut life) = self.world.get::<&mut Life>(unit) {
            *life = Life::Dead { timer: 0.0 };
        }
        // Do not strip force points — they earned the class.
        true
    }

    /// Board the nearest intact vehicle within `reach`. Empty tanks and tanks driven only by
    /// an allied bot are always boardable for the player (the bot is kicked out). Enemy-occupied
    /// tanks cannot be taken while a driver is present.
    pub fn try_board(&mut self, unit: Entity, reach: f32, own_team_only: bool) -> bool {
        let Ok((pos, team, life)) = self.world.query_one_mut::<(&Position, &Team, &Life)>(unit).map(|(p, t, l)| (p.0, t.0, *l)) else { return false };
        if !matches!(life, Life::Alive) {
            return false;
        }
        let mut best: Option<(Entity, f32, Option<Entity>)> = None;
        for (e, (p, v)) in self.world.query::<(&Position, &Vehicle)>().iter() {
            if v.hp <= 0.0 {
                continue;
            }
            if own_team_only && v.team != team && v.driver.is_none() {
                // empty enemy tank still allowed when own_team_only is false only
            }
            let mut eject: Option<Entity> = None;
            if let Some(dr) = v.driver {
                if dr == unit {
                    continue;
                }
                let dr_is_player = self.world.get::<&Player>(dr).is_ok();
                let dr_team = self.world.get::<&Team>(dr).map(|t| t.0).unwrap_or(255);
                // Never steal from a human player. Enemy-occupied: leave alone.
                if dr_is_player || dr_team != team {
                    continue;
                }
                // Allied bot — kick them out when we board.
                eject = Some(dr);
            } else if own_team_only && v.team != team {
                continue;
            }
            let d = p.0.dist(pos) - HOVER_TANK.radius;
            if d <= reach && best.map_or(true, |(_, bd, _)| d < bd) {
                best = Some((e, d, eject));
            }
        }
        let Some((ve, _, eject)) = best else { return false };
        if let Some(bot) = eject {
            self.exit_vehicle(bot);
        }
        if let Ok(mut v) = self.world.get::<&mut Vehicle>(ve) {
            v.driver = Some(unit);
            v.team = team;
        }
        if let Ok(mut l) = self.world.get::<&mut Life>(unit) {
            *l = Life::Seated { vehicle: ve };
        }
        true
    }

    fn exit_vehicle(&mut self, unit: Entity) {
        let Some(ve) = self.vehicle_of(unit) else { return };
        let (vpos, heading) = self.world.get::<&Position>(ve).map(|p| p.0).ok().zip(self.world.get::<&Vehicle>(ve).map(|v| v.heading).ok()).unwrap_or((Vec2::ZERO, 0.0));
        let mut spot = vpos;
        for k in 0..16 {
            let a = heading + std::f32::consts::FRAC_PI_2 + k as f32 * std::f32::consts::TAU / 16.0;
            let c = vpos + Vec2::from_angle(a) * (HOVER_TANK.radius + 1.0);
            if !self.map.circle_blocked(c, self.config.tuning.unit_radius + 0.1) {
                spot = c;
                break;
            }
        }
        if let Ok(mut v) = self.world.get::<&mut Vehicle>(ve) {
            v.driver = None;
        }
        let z = self.map.terrain_at(spot);
        if let Ok((p, b, l)) = self.world.query_one_mut::<(&mut Position, &mut Body, &mut Life)>(unit) {
            p.0 = spot;
            *b = Body { z, vz: 0.0, grounded: true };
            *l = Life::Alive;
        }
    }

    fn vehicle_system(&mut self) {
        let d = HOVER_TANK;
        let ents: Vec<Entity> = self.world.query::<&Vehicle>().iter().map(|(e, _)| e).collect();
        let mut shots: Vec<(Vec3, Vec3, Projectile)> = Vec::new();
        for e in ents {
            let (mut v, mut pos, mut body) = {
                let (v, p, b) = self.world.query_one_mut::<(&Vehicle, &Position, &Body)>(e).expect("vehicle");
                (*v, p.0, *b)
            };
            if v.hp <= 0.0 {
                v.wreck = (v.wreck - DT).max(0.0);
                *self.world.query_one_mut::<&mut Vehicle>(e).expect("vehicle") = v;
                continue;
            }
            let input = v.driver.and_then(|dr| self.world.get::<&Input>(dr).ok().map(|i| *i)).unwrap_or_default();
            let target = if input.throttle >= 0.0 { input.throttle * d.max_speed } else { input.throttle * d.reverse_speed };
            let a = d.accel * self.config.tuning.vehicle_accel * DT;
            v.speed += (target - v.speed).clamp(-a, a);
            v.heading += input.steer.clamp(-1.0, 1.0) * d.turn_rate * self.config.tuning.vehicle_turn_mult * DT;
            let want = Vec2::from_angle(v.heading) * v.speed * DT;
            let np = self.map.move_circle(pos, want, d.radius);
            if want.len() > 1e-4 && (np - pos).len() < want.len() * 0.5 {
                v.speed *= 0.4; // bump
            }
            pos = np;
            body.z = self.map.terrain_at(pos);

            v.cooldown = (v.cooldown - DT).max(0.0);
            if let Some(dr) = v.driver {
                v.turret_yaw = input.aim;
                v.turret_pitch = input.pitch.clamp(-0.3, 0.7);
                if input.fire && v.cooldown <= 0.0 {
                    v.cooldown = d.weapon.cooldown;
                    let dir = Vec3::from_angles(v.turret_yaw + self.rng.bell() * d.weapon.spread, v.turret_pitch + self.rng.bell() * d.weapon.spread);
                    let muzzle = Vec3::new(pos.x, pos.y, body.z + d.hover + 1.5) + dir * 2.6;
                    shots.push((
                        muzzle,
                        dir * d.weapon.speed,
                        Projectile { owner: dr, team: v.team, damage: d.weapon.damage * self.config.tuning.damage_scale, splash: d.weapon.splash, ttl: d.weapon.range / d.weapon.speed, weapon: d.weapon.name, anti_armor: 1.0 },
                    ));
                }
                // the seated unit rides along (keeps cameras, spawns and HUD consistent)
                if let Ok((p, b, f, pt)) = self.world.query_one_mut::<(&mut Position, &mut Body, &mut Facing, &mut Pitch)>(dr) {
                    p.0 = pos;
                    b.z = body.z + d.hover;
                    f.0 = input.aim;
                    pt.0 = input.pitch;
                }
            }
            let (vm, pm, bm) = self.world.query_one_mut::<(&mut Vehicle, &mut Position, &mut Body)>(e).expect("vehicle");
            *vm = v;
            pm.0 = pos;
            bm.z = body.z;
        }
        for (m, vel, proj) in shots {
            self.world.spawn((Position(m.xy()), Velocity(vel.xy()), Body { z: m.z, vz: vel.z, grounded: false }, proj));
        }
    }

    pub fn damage_vehicle(&mut self, e: Entity, amount: f32, source: Option<Entity>) {
        let died = match self.world.get::<&mut Vehicle>(e) {
            Ok(mut v) if v.hp > 0.0 => {
                v.hp -= amount;
                v.hp <= 0.0
            }
            _ => false,
        };
        if died {
            self.destroy_vehicle(e, source);
        }
    }

    fn destroy_vehicle(&mut self, e: Entity, killer: Option<Entity>) {
        let (pos, z, driver, team) = {
            let (p, b, v) = self.world.query_one_mut::<(&Position, &Body, &mut Vehicle)>(e).expect("vehicle");
            let out = (p.0, b.z, v.driver, v.team);
            v.hp = 0.0;
            v.wreck = HOVER_TANK.respawn;
            v.speed = 0.0;
            v.driver = None;
            out
        };
        let centre = Vec3::from_xy(pos, z + 1.0);
        self.push_cosmetic(Event::Explosion { pos: centre, radius: 5.0 });
        self.events.push(Event::VehicleDestroyed { vehicle: e, killer });
        if let Some(k) = killer {
            if let Ok((kt, ks)) = self.world.query_one_mut::<(&Team, &mut Score)>(k) {
                if kt.0 != team {
                    ks.points += self.config.tuning.vehicle_kill_points;
                }
            }
        }
        if let Some(dr) = driver {
            self.kill_unit(dr, killer, "Vehicle explosion");
        }
        // The blast hurts everyone nearby, friend or foe.
        let units = self.alive_snapshot();
        let mut dmg = DamageList::new();
        let mut vdmg = VehDamageList::new();
        explode(&self.map, centre, self.config.tuning.vehicle_explosion_radius, self.config.tuning.vehicle_explosion_damage * self.config.tuning.damage_scale, killer.unwrap_or(e), 255, "Vehicle explosion", 0.0, &units, &[], &mut dmg, &mut vdmg);
        for (t, amt, src, w, head) in dmg {
            self.apply_damage_ex(t, amt, src, w, head);
        }
    }

    // ---------------------------------------------------------------- infantry systems

    /// Turn `Input` into movement, jumps, rolls, shots, melee, reloads and abilities.
    fn control_system(&mut self) {
        let mut out = Outputs::default();
        {
            let Game { world, rng, .. } = self;
            let mut mine_count: std::collections::HashMap<Entity, usize> = std::collections::HashMap::new();
            for (_, m) in world.query::<&Mine>().iter() {
                *mine_count.entry(m.owner).or_insert(0) += 1;
            }
            for (e, (pos, vel, facing, pitch, body, team, class, life, cd, st, input, ammo)) in world.query_mut::<(
                &Position,
                &mut Velocity,
                &mut Facing,
                &mut Pitch,
                &mut Body,
                &Team,
                &Class,
                &Life,
                &mut Cooldowns,
                &mut Status,
                &Input,
                &mut Ammo,
            )>() {
                if !matches!(life, Life::Alive) {
                    vel.0 = Vec2::ZERO;
                    continue;
                }
                let d = def(class.0);
                let w = &d.weapon;
                let here = Vec3::from_xy(pos.0, body.z);
                facing.0 = input.aim;
                pitch.0 = input.pitch.clamp(-self.config.tuning.pitch_limit, self.config.tuning.pitch_limit);
                for t in [&mut cd.weapon, &mut cd.ability, &mut cd.ability2, &mut cd.roll] {
                    *t = (*t - DT).max(0.0);
                }
                for t in [&mut st.dash, &mut st.shield, &mut st.cloak, &mut st.roll, &mut st.overdrive, &mut st.rally, &mut st.spotted, &mut st.swing, &mut st.deflected] {
                    *t = (*t - DT).max(0.0);
                }
                if st.spotted <= 0.0 {
                    st.spotted_by = None;
                }
                for slot in st.hit_by.iter_mut() {
                    if let Some((_, age)) = slot {
                        *age += DT;
                        if *age > self.config.tuning.assist_window {
                            *slot = None;
                        }
                    }
                }
                st.impulse = st.impulse * (1.0 - if body.grounded { self.config.tuning.impulse_decay } else { self.config.tuning.impulse_decay * 0.05 } * DT);
                let e_roll = input.roll && !cd.roll_latch;
                cd.roll_latch = input.roll;
                let e_reload = input.reload && !cd.reload_latch;
                cd.reload_latch = input.reload;
                let e_ab = input.ability && !cd.ability_latch;
                cd.ability_latch = input.ability;
                let e_ab2 = input.ability2 && !cd.ability2_latch;
                cd.ability2_latch = input.ability2;

                // ---- roll / dodge: a short, fast tumble; no shooting while it lasts
                if e_roll && cd.roll <= 0.0 && body.grounded && st.roll <= 0.0 {
                    st.roll = self.config.tuning.roll_time;
                    st.roll_dir = if input.move_dir.len_sq() > 0.01 { input.move_dir.norm() } else { Vec2::from_angle(input.aim) };
                    cd.roll = self.config.tuning.roll_cooldown;
                    ammo.reload = 0.0; // rolling interrupts a reload
                    out.sfx.push((Sfx::Roll, here));
                }
                let rolling = st.roll > 0.0;

                // ---- movement (accelerated toward stick target for tunable snappiness)
                let tun = &self.config.tuning;
                let mut dir = input.move_dir.clamp_len(1.0);
                let mut speed = self.config.tuning.class_speed(class.0) * if st.rally > 0.0 { tun.rally_speed_mult } else { 1.0 };
                if st.dash > 0.0 {
                    dir = if dir.len_sq() < 0.01 { Vec2::from_angle(input.aim) } else { dir.norm() };
                    speed *= tun.dash_speed_mult;
                }
                let target = dir * speed;
                if rolling {
                    vel.0 = st.roll_dir * tun.roll_speed * (0.55 + 0.45 * st.roll / tun.roll_time);
                } else {
                    let rate = if body.grounded {
                        if dir.len_sq() < 0.0001 { tun.move_accel + tun.move_friction } else { tun.move_accel }
                    } else {
                        tun.move_accel * tun.air_control
                    };
                    let k = (rate * DT).min(1.0);
                    vel.0 = vel.0 + (target - vel.0) * k;
                }
                if input.jump && body.grounded && !rolling {
                    body.vz = tun.jump_speed;
                    body.grounded = false;
                    out.sfx.push((Sfx::Jump, here));
                }

                // ---- reload
                let overdrive = st.overdrive > 0.0;
                let reload_time = w.reload * if overdrive { self.config.tuning.overdrive_reload_mult } else { 1.0 };
                let can_reload = !w.melee && w.clip > 0 && ammo.reload <= 0.0 && ammo.clip < w.clip && ammo.reserve > 0 && !rolling;
                if e_reload && can_reload {
                    ammo.reload = reload_time;
                    out.sfx.push((Sfx::ReloadStart, here));
                }
                if ammo.reload > 0.0 {
                    ammo.reload -= DT;
                    if ammo.reload <= 0.0 {
                        let take = (w.clip - ammo.clip).min(ammo.reserve);
                        ammo.clip += take;
                        ammo.reserve -= take;
                        ammo.reload = 0.0;
                        out.sfx.push((Sfx::ReloadDone, here));
                    }
                }

                // ---- primary fire (guns and swords)
                if input.fire && !rolling && ammo.reload <= 0.0 && cd.weapon <= 0.0 {
                    if w.melee {
                        cd.weapon = if class.0 == ClassId::Knight { self.config.tuning.scaled_cooldown(class.0, self.config.tuning.sword_cooldown) } else { self.config.tuning.scaled_cooldown(class.0, w.cooldown) };
                        st.swing = self.config.tuning.sword_swing_time;
                        let mdmg = if class.0 == ClassId::Knight { self.config.tuning.scaled_damage(class.0, self.config.tuning.sword_damage) } else { self.config.tuning.scaled_damage(class.0, w.damage) };
                        let mreach = if class.0 == ClassId::Knight { self.config.tuning.sword_reach } else { w.range };
                        out.melee.push((e, pos.0, input.aim, body.z, team.0, mreach, mdmg));
                        out.sfx.push((Sfx::SwordSwing, here));
                    } else if w.clip > 0 && ammo.clip == 0 {
                        cd.weapon = self.config.tuning.dry_fire_cooldown;
                        out.sfx.push((Sfx::DryFire, here));
                        if ammo.reserve > 0 {
                            ammo.reload = reload_time;
                            out.sfx.push((Sfx::ReloadStart, here));
                        }
                    } else {
                        cd.weapon = self.config.tuning.scaled_cooldown(class.0, w.cooldown) * if overdrive { self.config.tuning.overdrive_rof_mult } else { 1.0 };
                        if w.clip > 0 {
                            ammo.clip -= 1;
                        }
                        let eye = Vec3::from_xy(pos.0, body.z + self.config.tuning.eye_height);
                        for _ in 0..w.pellets {
                            let dir = Vec3::from_angles(input.aim + rng.bell() * w.spread, pitch.0 + rng.bell() * w.spread);
                            let anti = if w.splash > 0.0 { 2.0 } else { 0.15 };
                            out.shots.push((
                                eye + dir * 0.6,
                                dir * w.speed,
                                Projectile { owner: e, team: team.0, damage: self.config.tuning.scaled_damage(class.0, w.damage), splash: w.splash, ttl: w.range / w.speed, weapon: w.name, anti_armor: anti },
                            ));
                        }
                        out.sfx.push((Sfx::Shot(w.name), eye));
                        if w.clip > 0 && ammo.clip == 0 && ammo.reserve > 0 {
                            ammo.reload = reload_time; // auto-reload after the last round
                            out.sfx.push((Sfx::ReloadStart, here));
                        }
                    }
                }

                // ---- abilities (press to use)
                if e_ab && d.ability != Ability::None && cd.ability <= 0.0 && !rolling {
                    let mut a = Actor { e, pos: pos.0, aim: input.aim, pitch: pitch.0, mv: input.move_dir, team: team.0, body: &mut *body, st: &mut *st, ammo: &mut *ammo };
                    if use_ability(d.ability, &mut a, &mut out, &mut mine_count, &self.config.tuning) {
                        cd.ability = d.ability_cooldown;
                    }
                }
                if e_ab2 && d.ability2 != Ability::None && cd.ability2 <= 0.0 && !rolling {
                    let mut a = Actor { e, pos: pos.0, aim: input.aim, pitch: pitch.0, mv: input.move_dir, team: team.0, body: &mut *body, st: &mut *st, ammo: &mut *ammo };
                    if use_ability(d.ability2, &mut a, &mut out, &mut mine_count, &self.config.tuning) {
                        cd.ability2 = d.ability2_cooldown;
                    }
                }
            }
        }
        self.apply_outputs(out);
    }

    fn movement_system(&mut self) {
        let Game { world, map, .. } = self;
        for (_, (pos, vel, body, life, st)) in world.query_mut::<(&mut Position, &Velocity, &mut Body, &Life, &Status)>() {
            if !matches!(life, Life::Alive) {
                continue;
            }
            if vel.0.len_sq() > 0.0 {
                pos.0 = map.move_circle_z(pos.0, vel.0 * DT, self.config.tuning.unit_radius, body.z);
            }
            if st.impulse.len_sq() > 0.04 {
                pos.0 = map.move_circle_z(pos.0, st.impulse * DT, self.config.tuning.unit_radius, body.z);
            }
            let support = map.support_height(pos.0, self.config.tuning.unit_radius, body.z);
            if body.grounded {
                if support >= body.z - 1e-3 || body.z - support < 0.35 {
                    body.z = support; // step up, or follow the slope down
                } else {
                    body.grounded = false; // walked off a ledge
                    body.vz = 0.0;
                }
            }
            if !body.grounded {
                body.vz -= self.config.tuning.gravity * DT;
                body.z += body.vz * DT;
                if body.z <= support && body.vz <= 0.0 {
                    body.z = support;
                    body.vz = 0.0;
                    body.grounded = true;
                }
            }
        }
        // Soft unit-vs-unit separation so squads don't stack into one blob.
        let snap: Vec<(Entity, Vec2)> =
            world.query::<(&Position, &Life)>().iter().filter(|(_, (_, l))| matches!(l, Life::Alive)).map(|(e, (p, _))| (e, p.0)).collect();
        let mut push = vec![Vec2::ZERO; snap.len()];
        let min = self.config.tuning.unit_radius * 2.0;
        for i in 0..snap.len() {
            for j in i + 1..snap.len() {
                let d = snap[i].1 - snap[j].1;
                let dist = d.len();
                if dist < min {
                    let n = if dist > 1e-4 { d * (1.0 / dist) } else { Vec2::from_angle(i as f32) };
                    let o = (min - dist) * 0.5;
                    push[i] += n * o;
                    push[j] += -n * o;
                }
            }
        }
        for ((e, _), p) in snap.iter().zip(push) {
            if p.len_sq() > 0.0 {
                if let Ok((pos, body)) = world.query_one_mut::<(&mut Position, &Body)>(*e) {
                    pos.0 = map.move_circle_z(pos.0, p, self.config.tuning.unit_radius, body.z);
                }
            }
        }
    }

    pub(crate) fn alive_snapshot(&self) -> Vec<UnitSnap> {
        self.world
            .query::<(&Position, &Body, &Team, &Life, &Status, &Class, &Facing, &Input)>()
            .iter()
            .filter(|(_, (_, _, _, l, _, _, _, _))| matches!(l, Life::Alive))
            .map(|(e, (p, b, t, _, st, c, f, inp))| UnitSnap {
                e,
                pos: p.0,
                z: b.z,
                team: t.0,
                h: if st.roll > 0.0 { self.config.tuning.roll_height } else { self.config.tuning.unit_height },
                knight: c.0 == ClassId::Knight,
                swinging: st.swing > 0.0,
                blocking: c.0 == ClassId::Knight && inp.block,
                facing: f.0,
            })
            .collect()
    }

    fn projectile_system(&mut self) {
        let ff = self.config.friendly_fire;
        let units = self.alive_snapshot();
        let vehicles = self.vehicle_snapshot();
        let projs: Vec<(Entity, Vec2, f32, Vec2, f32, Projectile)> =
            self.world.query::<(&Position, &Body, &Velocity, &Projectile)>().iter().map(|(e, (p, b, v, pr))| (e, p.0, b.z, v.0, b.vz, *pr)).collect();
        let mut dmg = DamageList::new();
        let mut vdmg = VehDamageList::new();
        let mut despawn: Vec<Entity> = Vec::new();
        let mut updates: Vec<(Entity, Vec3, f32)> = Vec::new();
        let mut booms: Vec<(Vec3, f32)> = Vec::new();
        // (projectile, knight, knight team, point, new velocity)
        let mut deflects: Vec<(Entity, Entity, u8, Vec3, Vec3)> = Vec::new();
        let veh_height = HOVER_TANK.hover + 1.8;

        for (pe, pos, z, vel, vz, pr) in projs {
            let a = Vec3::from_xy(pos, z);
            let b = Vec3::new(pos.x + vel.x * DT, pos.y + vel.y * DT, z + vz * DT);
            let wall_t = self.map.ray_hit(a, b);
            let reach = wall_t.unwrap_or(1.0);
            let seg = b - a;
            let seg2 = seg.xy();
            let l2 = seg2.len_sq();
            let closest = |c: Vec2| if l2 > 1e-9 { ((c - pos).dot(seg2) / l2).clamp(0.0, 1.0) } else { 0.0 };

            let mut hit: Option<(Target, f32)> = None;
            for u in units.iter().filter(|u| u.e != pr.owner && (ff || u.team != pr.team)) {
                let t = closest(u.pos);
                if t > reach || (pos + seg2 * t).dist(u.pos) > self.config.tuning.unit_radius + 0.1 {
                    continue;
                }
                let zz = a.z + seg.z * t;
                if zz >= u.z - 0.05 && zz <= u.z + u.h + 0.05 && hit.map_or(true, |(_, bt)| t < bt) {
                    hit = Some((Target::Unit(u.e, u.h >= self.config.tuning.unit_height && zz > u.z + self.config.tuning.headshot_height), t));
                }
            }
            for v in vehicles.iter().filter(|v| (ff || v.team != pr.team) && v.driver != Some(pr.owner)) {
                let t = closest(v.pos);
                if t > reach || (pos + seg2 * t).dist(v.pos) > HOVER_TANK.radius + 0.1 {
                    continue;
                }
                let zz = a.z + seg.z * t;
                if zz >= v.z && zz <= v.z + veh_height && hit.map_or(true, |(_, bt)| t < bt) {
                    hit = Some((Target::Vehicle(v.e), t));
                }
            }

            // Knights deflect bolts that strike them from the front.
            if let Some((Target::Unit(ue, _), t)) = hit {
                if pr.splash <= 0.0 {
                    if let Some(u) = units.iter().find(|u| u.e == ue && u.knight) {
                        let back = Vec2::new(-vel.x, -vel.y);
                        let chance = if u.blocking { 1.0 } else if u.swinging { self.config.tuning.deflect_chance_swing } else { self.config.tuning.deflect_chance };
                        if angle_diff(u.facing, back.angle()).abs() < self.config.tuning.deflect_arc && self.rng.chance(chance) {
                            let nv = Vec2::from_angle(back.angle() + self.rng.bell() * 0.3) * vel.len();
                            deflects.push((pe, ue, u.team, a + seg * t, Vec3::from_xy(nv, -vz * 0.4)));
                            continue;
                        }
                    }
                }
            }

            let ttl = pr.ttl - DT;
            let impact: Option<(Vec3, Option<Target>)> = match hit {
                Some((tg, t)) => Some((a + seg * t, Some(tg))),
                None if wall_t.is_some() => Some((self.map.ray_hit_point(a, b).unwrap_or(a), None)),
                None if ttl <= 0.0 && pr.splash > 0.0 => Some((b, None)),
                None => None,
            };
            match impact {
                Some((ip, tg)) => {
                    despawn.push(pe);
                    if pr.splash > 0.0 {
                        let hurt = if ff { 255 } else { pr.team };
                        explode(&self.map, ip, pr.splash, pr.damage, pr.owner, hurt, pr.weapon, pr.anti_armor, &units, &vehicles, &mut dmg, &mut vdmg);
                        booms.push((ip, pr.splash));
                    } else {
                        match tg {
                            Some(Target::Unit(ue, head)) => {
                                dmg.push((ue, pr.damage * if head { self.config.tuning.headshot_mult } else { 1.0 }, Some(pr.owner), pr.weapon, head));
                            }
                            Some(Target::Vehicle(ve)) => vdmg.push((ve, pr.damage * pr.anti_armor, Some(pr.owner))),
                            None => {}
                        }
                    }
                }
                None if ttl <= 0.0 => despawn.push(pe),
                None => updates.push((pe, b, ttl)),
            }
        }
        for (pe, np, ttl) in updates {
            if let Ok((p, bd, pr)) = self.world.query_one_mut::<(&mut Position, &mut Body, &mut Projectile)>(pe) {
                p.0 = np.xy();
                bd.z = np.z;
                pr.ttl = ttl;
            }
        }
        for (pe, knight, team, at, nv) in deflects {
            if let Ok((p, bd, vv, pr)) = self.world.query_one_mut::<(&mut Position, &mut Body, &mut Velocity, &mut Projectile)>(pe) {
                p.0 = at.xy() + nv.xy().norm() * 0.5;
                bd.z = at.z;
                bd.vz = nv.z;
                vv.0 = nv.xy();
                pr.owner = knight;
                pr.team = team;
                pr.ttl = pr.ttl.max(0.6);
            }
            if let Ok(mut st) = self.world.get::<&mut Status>(knight) {
                st.deflected = 0.25;
            }
            self.push_cosmetic(Event::Sfx { kind: Sfx::Deflect, pos: at });
        }
        for e in despawn {
            let _ = self.world.despawn(e);
        }
        for (pos, radius) in booms {
            self.push_cosmetic(Event::Explosion { pos, radius });
        }
        for (target, amount, source, weapon, head) in dmg {
            self.apply_damage_ex(target, amount, source, weapon, head);
        }
        for (ve, amount, source) in vdmg {
            self.damage_vehicle(ve, amount, source);
        }
    }

    fn mine_system(&mut self) {
        let ff = self.config.friendly_fire;
        let units = self.alive_snapshot();
        let vehicles = self.vehicle_snapshot();
        let mines: Vec<(Entity, Vec2, f32, Mine)> = self.world.query::<(&Position, &Body, &Mine)>().iter().map(|(e, (p, b, m))| (e, p.0, b.z, *m)).collect();
        let mut dmg = DamageList::new();
        let mut vdmg = VehDamageList::new();
        let mut booms = Vec::new();
        for (me, pos, z, m) in mines {
            if m.arm > 0.0 {
                if let Ok(mm) = self.world.query_one_mut::<&mut Mine>(me) {
                    mm.arm -= DT;
                }
                continue;
            }
            // Mines only *trigger* on enemies (allies can walk over them safely); the blast itself
            // hurts everyone nearby when friendly fire is on.
            let on_foot = units.iter().any(|u| u.team != m.team && u.pos.dist(pos) < self.config.tuning.mine_trigger && (u.z - z).abs() < 1.5);
            let under_tank = vehicles.iter().any(|v| v.team != m.team && v.pos.dist(pos) < HOVER_TANK.radius + 0.8);
            if on_foot || under_tank {
                let centre = Vec3::from_xy(pos, z + 0.2);
                let hurt = if ff { 255 } else { m.team };
                explode(&self.map, centre, self.config.tuning.mine_splash, self.config.tuning.mine_damage * self.config.tuning.damage_scale, m.owner, hurt, "Mine", 2.0, &units, &vehicles, &mut dmg, &mut vdmg);
                booms.push(centre);
                let _ = self.world.despawn(me);
            }
        }
        for c in booms {
            self.push_cosmetic(Event::Explosion { pos: c, radius: self.config.tuning.mine_splash });
        }
        for (target, amount, source, weapon, head) in dmg {
            self.apply_damage_ex(target, amount, source, weapon, head);
        }
        for (ve, amount, source) in vdmg {
            self.damage_vehicle(ve, amount, source);
        }
    }

    fn apply_outputs(&mut self, out: Outputs) {
        let Outputs { shots, mines, grenades, melee, pushes, rallies, sensors, sfx } = out;
        for (p, v, proj) in shots {
            self.world.spawn((Position(p.xy()), Velocity(v.xy()), Body { z: p.z, vz: v.z, grounded: false }, proj));
        }
        for (p, z, m) in mines {
            self.world.spawn((Position(p), Body { z, vz: 0.0, grounded: true }, m));
        }
        for (p, v, g) in grenades {
            self.world.spawn((Position(p.xy()), Velocity(v.xy()), Body { z: p.z, vz: v.z, grounded: false }, g));
        }
        for (kind, pos) in sfx {
            self.push_cosmetic(Event::Sfx { kind, pos });
        }
        if !rallies.is_empty() || !sensors.is_empty() {
            for (_, (pos, team, life, st)) in self.world.query_mut::<(&Position, &Team, &Life, &mut Status)>() {
                if !matches!(life, Life::Alive) {
                    continue;
                }
                for (c, t) in &rallies {
                    if team.0 == *t && pos.0.dist(*c) < self.config.tuning.rally_range {
                        st.rally = self.config.tuning.rally_time;
                    }
                }
                for (c, t, caster) in &sensors {
                    if team.0 != *t && pos.0.dist(*c) < self.config.tuning.sensor_range {
                        st.spotted = self.config.tuning.sensor_time;
                        st.spotted_by = Some(*caster);
                    }
                }
            }
        }
        for m in melee {
            self.resolve_melee(m);
        }
        for p in pushes {
            self.resolve_push(p);
        }
    }

    /// A sword swing: everything in a frontal arc within reach, walls permitting.
    fn resolve_melee(&mut self, (att, pos, yaw, z, team, reach, damage): (Entity, Vec2, f32, f32, u8, f32, f32)) {
        let ff = self.config.friendly_fire;
        let from = Vec3::from_xy(pos, z + 1.3);
        let units = self.alive_snapshot();
        let mut hits: Vec<(Entity, Vec3)> = Vec::new();
        for u in units.iter().filter(|u| u.e != att && (ff || u.team != team)) {
            let rel = u.pos - pos;
            let dist = rel.len();
            if dist > reach + self.config.tuning.unit_radius || (u.z - z).abs() > 1.6 || (dist > 0.6 && angle_diff(yaw, rel.angle()).abs() > self.config.tuning.sword_arc) {
                continue;
            }
            let chest = Vec3::from_xy(u.pos, u.z + u.h * 0.55);
            if self.map.los3(from, chest) {
                hits.push((u.e, chest));
            }
        }
        for (e, at) in hits {
            let att_force = self.world.get::<&Class>(att).map(|c| def(c.0).force).unwrap_or(false);
            if att_force && self.force_attack_blocked(e, pos) {
                if let Ok(mut st) = self.world.get::<&mut Status>(e) {
                    st.deflected = 0.3;
                }
                self.push_cosmetic(Event::Sfx { kind: Sfx::Deflect, pos: at });
                continue;
            }
            self.apply_damage_ex(e, damage, Some(att), "Laser Sword", false);
            self.push_cosmetic(Event::Sfx { kind: Sfx::SwordHit, pos: at });
        }
        let vehicles = self.vehicle_snapshot();
        for v in vehicles.iter().filter(|v| ff || v.team != team) {
            let rel = v.pos - pos;
            if rel.len() < reach + HOVER_TANK.radius && angle_diff(yaw, rel.angle()).abs() < self.config.tuning.sword_arc {
                self.damage_vehicle(v.e, damage * 0.4, Some(att));
                self.push_cosmetic(Event::Sfx { kind: Sfx::SwordHit, pos: Vec3::from_xy(v.pos, v.z + 1.0) });
            }
        }
    }

    /// Force Pull: yank units toward the caster; drag projectiles/grenades in. Blockable by a blocking Force user.
    fn resolve_push(&mut self, (pusher, pos, yaw, z, team): (Entity, Vec2, f32, f32, u8)) {
        let ff = self.config.friendly_fire;
        let from = Vec3::from_xy(pos, z + 1.3);
        let units = self.alive_snapshot();
        let mut pulled: Vec<(Entity, Vec2, f32)> = Vec::new();
        for u in units.iter().filter(|u| u.e != pusher && (ff || u.team != team)) {
            let rel = u.pos - pos;
            let dist = rel.len();
            if dist > self.config.tuning.force_pull_range || (dist > 0.6 && angle_diff(yaw, rel.angle()).abs() > self.config.tuning.force_pull_arc) {
                continue;
            }
            if self.map.los3(from, Vec3::from_xy(u.pos, u.z + u.h * 0.55)) {
                // Pull direction is toward the caster.
                let toward = if dist > 0.01 { -rel.norm() } else { Vec2::ZERO };
                pulled.push((u.e, toward, dist));
            }
        }
        for (e, dir, dist) in pulled {
            // Force users holding block can nullify enemy Force pulls from the front.
            let blocked = self.force_attack_blocked(e, pos);
            if blocked {
                if let Ok(mut st) = self.world.get::<&mut Status>(e) {
                    st.deflected = 0.3;
                }
                self.push_cosmetic(Event::Sfx {
                    kind: Sfx::Deflect,
                    pos: self.eye_of(e).unwrap_or(from),
                });
                continue;
            }
            if let Ok((st, body)) = self.world.query_one_mut::<(&mut Status, &mut Body)>(e) {
                st.impulse = dir * (self.config.tuning.force_pull_speed * (0.55 + 0.45 * dist / self.config.tuning.force_pull_range));
                if body.grounded {
                    body.vz = 3.0;
                    body.grounded = false;
                }
            }
            self.apply_damage_ex(e, self.config.tuning.force_pull_damage, Some(pusher), "Force Pull", false);
        }
        // Projectiles/grenades are dragged toward the caster.
        for (_, (p, v, b, pr)) in self.world.query_mut::<(&Position, &mut Velocity, &mut Body, &mut Projectile)>() {
            let rel = p.0 - pos;
            let dist = rel.len();
            if dist > 0.2 && dist < 7.0 && angle_diff(yaw, rel.angle()).abs() < self.config.tuning.force_pull_arc && (b.z - z).abs() < 3.0 {
                let toward = -rel.norm();
                v.0 = toward * v.0.len().max(12.0);
                b.vz = (z + 1.2 - b.z) * 2.0;
                pr.owner = pusher;
                pr.team = team;
                pr.ttl = pr.ttl.max(0.8);
            }
        }
        for (_, (p, v, b, _)) in self.world.query_mut::<(&Position, &mut Velocity, &mut Body, &Grenade)>() {
            let rel = p.0 - pos;
            if rel.len() < self.config.tuning.force_pull_range && angle_diff(yaw, rel.angle()).abs() < self.config.tuning.force_pull_arc {
                v.0 = -rel.norm() * 14.0;
                b.vz = 3.0;
            }
        }
    }

    /// True if `target` is a Force user holding block against an attack from `from`.
    fn force_attack_blocked(&self, target: Entity, from: Vec2) -> bool {
        let class = self.world.get::<&Class>(target).map(|c| c.0).ok();
        let Some(class) = class else { return false };
        if !def(class).force {
            return false;
        }
        let pos = self.world.get::<&Position>(target).map(|p| p.0).unwrap_or(Vec2::ZERO);
        let facing = self.world.get::<&Facing>(target).map(|f| f.0).unwrap_or(0.0);
        let blocking = self.world.get::<&Input>(target).map(|i| i.block).unwrap_or(false);
        let swinging = self.world.get::<&Status>(target).map(|s| s.swing > 0.0).unwrap_or(false);
        if !(blocking || swinging) {
            return false;
        }
        let rel = from - pos;
        if rel.len_sq() < 1e-6 {
            return true;
        }
        angle_diff(facing, rel.angle()).abs() < self.config.tuning.deflect_arc
    }

    /// Grenades: ballistic arc, bounce off terrain/walls/crates, explode when the fuse ends.
    fn grenade_system(&mut self) {
        let gs: Vec<(Entity, Vec2, f32, Vec2, f32, Grenade)> =
            self.world.query::<(&Position, &Body, &Velocity, &Grenade)>().iter().map(|(e, (p, b, v, g))| (e, p.0, b.z, v.0, b.vz, *g)).collect();
        if gs.is_empty() {
            return;
        }
        let r = 0.12;
        let mut booms: Vec<(Entity, Vec3, Grenade)> = Vec::new();
        let mut bounces: Vec<Vec3> = Vec::new();
        for (ge, mut p, mut z, mut v, mut vz, g) in gs {
            let fuse = g.fuse - DT;
            vz -= self.config.tuning.grenade_gravity * DT;
            let nx = Vec2::new(p.x + v.x * DT, p.y);
            if self.map.circle_blocked_z(nx, r, z - 0.3) {
                v.x = -v.x * 0.5;
                bounces.push(Vec3::from_xy(p, z));
            } else {
                p = nx;
            }
            let ny = Vec2::new(p.x, p.y + v.y * DT);
            if self.map.circle_blocked_z(ny, r, z - 0.3) {
                v.y = -v.y * 0.5;
                bounces.push(Vec3::from_xy(p, z));
            } else {
                p = ny;
            }
            z += vz * DT;
            let floor = self.map.support_height(p, r, z - 0.3) + 0.1;
            if z <= floor {
                z = floor;
                if vz < -1.5 {
                    vz = -vz * 0.4;
                    v = v * 0.7;
                    bounces.push(Vec3::from_xy(p, z));
                } else {
                    vz = 0.0;
                    v = v * 0.9;
                }
            }
            if fuse <= 0.0 {
                booms.push((ge, Vec3::from_xy(p, z), g));
            } else if let Ok((pp, bb, vv, gg)) = self.world.query_one_mut::<(&mut Position, &mut Body, &mut Velocity, &mut Grenade)>(ge) {
                pp.0 = p;
                bb.z = z;
                bb.vz = vz;
                vv.0 = v;
                gg.fuse = fuse;
            }
        }
        for at in bounces.into_iter().take(8) {
            self.push_cosmetic(Event::Sfx { kind: Sfx::GrenadeBounce, pos: at });
        }
        if booms.is_empty() {
            return;
        }
        let units = self.alive_snapshot();
        let vehicles = self.vehicle_snapshot();
        let mut dmg = DamageList::new();
        let mut vdmg = VehDamageList::new();
        for (ge, at, g) in booms {
            let _ = self.world.despawn(ge);
            let hurt = if self.config.friendly_fire { 255 } else { g.team };
            explode(&self.map, at, self.config.tuning.grenade_radius, self.config.tuning.grenade_damage, g.owner, hurt, "Frag Grenade", 1.0, &units, &vehicles, &mut dmg, &mut vdmg);
            self.push_cosmetic(Event::Explosion { pos: at, radius: self.config.tuning.grenade_radius });
        }
        for (t, amt, src, w, head) in dmg {
            self.apply_damage_ex(t, amt, src, w, head);
        }
        for (ve, amt, src) in vdmg {
            self.damage_vehicle(ve, amt, src);
        }
    }

    fn can_use_pickup(&self, unit: Entity, kind: PickupKind) -> bool {
        let (Ok(hp), Ok(class), Ok(ammo)) = (self.world.get::<&Health>(unit), self.world.get::<&Class>(unit), self.world.get::<&Ammo>(unit)) else {
            return false;
        };
        let d = def(class.0);
        match kind {
            PickupKind::Health => hp.cur < hp.max,
            PickupKind::Ammo => !d.weapon.melee && (ammo.reserve < d.weapon.reserve || ammo.clip < d.weapon.clip || ammo.grenades < d.grenades),
        }
    }

    pub fn spawn_pickup(&mut self, kind: PickupKind, at: Vec2, z: f32) -> Entity {
        self.world.spawn((Position(at), Body { z, vz: 0.0, grounded: true }, Pickup { kind, ttl: self.config.tuning.pickup_ttl }))
    }

    /// Health and ammo packs: expire, and are collected by running over them.
    fn pickup_system(&mut self) {
        let packs: Vec<(Entity, Vec2, f32, Pickup)> = self.world.query::<(&Position, &Body, &Pickup)>().iter().map(|(e, (p, b, k))| (e, p.0, b.z, *k)).collect();
        if packs.is_empty() {
            return;
        }
        let units = self.alive_snapshot();
        let mut expired = Vec::new();
        let mut taken: Vec<(Entity, Entity, PickupKind, Vec3)> = Vec::new();
        for (pe, pos, z, pk) in packs {
            let ttl = pk.ttl - DT;
            if ttl <= 0.0 {
                expired.push(pe);
                continue;
            }
            if let Ok(p) = self.world.query_one_mut::<&mut Pickup>(pe) {
                p.ttl = ttl;
            }
            for u in &units {
                if u.pos.dist(pos) < self.config.tuning.pickup_radius && (u.z - z).abs() < 1.5 && !taken.iter().any(|t| t.1 == u.e) && self.can_use_pickup(u.e, pk.kind) {
                    taken.push((pe, u.e, pk.kind, Vec3::from_xy(pos, z + 0.5)));
                    break;
                }
            }
        }
        for e in expired {
            let _ = self.world.despawn(e);
        }
        for (pe, ue, kind, at) in taken {
            if self.world.despawn(pe).is_err() {
                continue;
            }
            match kind {
                PickupKind::Health => {
                    if let Ok(mut h) = self.world.get::<&mut Health>(ue) {
                        h.cur = (h.cur + self.config.tuning.health_pack_hp).min(h.max);
                    }
                }
                PickupKind::Ammo => {
                    let class = self.world.get::<&Class>(ue).map(|c| c.0).unwrap_or(ClassId::Soldier);
                    let d = def(class);
                    if let Ok(mut a) = self.world.get::<&mut Ammo>(ue) {
                        a.reserve = (a.reserve + d.weapon.clip * 2).min(d.weapon.reserve);
                        a.grenades = (a.grenades + 1).min(d.grenades);
                    }
                }
            }
            let sfx = if kind == PickupKind::Health { Sfx::PickupHealth } else { Sfx::PickupAmmo };
            self.push_cosmetic(Event::Sfx { kind: sfx, pos: at });
            self.events.push(Event::PickedUp { unit: ue, kind });
        }
    }

    /// Standing in a command post you own slowly restocks ammo and grenades.
    fn supply_system(&mut self) {
        let owned: Vec<(Vec2, u8)> = self.map.posts.iter().zip(&self.posts).filter_map(|(d, s)| s.owner.map(|o| (d.pos, o))).collect();
        if owned.is_empty() {
            return;
        }
        let tick = self.tick;
        for (_, (pos, team, life, class, ammo)) in self.world.query_mut::<(&Position, &Team, &Life, &Class, &mut Ammo)>() {
            if !matches!(life, Life::Alive) || !owned.iter().any(|(p, t)| *t == team.0 && pos.0.dist(*p) < POST_RADIUS) {
                ammo.supply = 0.0;
                continue;
            }
            ammo.supply += DT;
            if ammo.supply >= 1.5 {
                ammo.supply = 0.0;
                let d = def(class.0);
                if !d.weapon.melee {
                    ammo.reserve = (ammo.reserve + d.weapon.clip / 2 + 1).min(d.weapon.reserve);
                }
                if ammo.grenades < d.grenades && (tick / 90) % 3 == 0 {
                    ammo.grenades += 1;
                }
            }
        }
    }

    pub fn apply_damage(&mut self, target: Entity, amount: f32, source: Option<Entity>, weapon: &'static str) {
        self.apply_damage_ex(target, amount, source, weapon, false);
    }

    /// Apply damage to a unit on foot; kills it if health runs out.
    pub(crate) fn apply_damage_ex(&mut self, target: Entity, amount: f32, source: Option<Entity>, weapon: &'static str, headshot: bool) {
        let (dealt, dead) = {
            let Ok((hp, life, st)) = self.world.query_one_mut::<(&mut Health, &Life, &mut Status)>(target) else {
                return;
            };
            if !matches!(*life, Life::Alive) {
                return;
            }
            let dealt = if st.shield > 0.0 { amount * self.config.tuning.shield_damage_factor } else { amount };
            hp.cur -= dealt;
            if let Some(src) = source {
                if src != target {
                    // refresh or insert assist credit for this attacker
                    let mut placed = false;
                    for slot in st.hit_by.iter_mut() {
                        if let Some((e, t)) = slot {
                            if *e == src {
                                *t = 0.0;
                                placed = true;
                                break;
                            }
                        }
                    }
                    if !placed {
                        if let Some(slot) = st.hit_by.iter_mut().find(|s| s.is_none()) {
                            *slot = Some((src, 0.0));
                        } else {
                            // replace oldest
                            let mut oldest = 0usize;
                            let mut best = -1.0f32;
                            for (i, slot) in st.hit_by.iter().enumerate() {
                                if let Some((_, age)) = slot {
                                    if *age > best {
                                        best = *age;
                                        oldest = i;
                                    }
                                }
                            }
                            st.hit_by[oldest] = Some((src, 0.0));
                        }
                    }
                }
            }
            (dealt, hp.cur <= 0.0)
        };
        self.push_cosmetic(Event::Damage { source, target, amount: dealt, headshot });
        if dead {
            self.kill_unit(target, source, weapon);
        }
    }

    /// The single death path: ticket loss, score, drops, kill event, bot class re-roll.
    fn kill_unit(&mut self, target: Entity, source: Option<Entity>, weapon: &'static str) {
        let (victim_team, vpos, vz) = {
            let Ok((life, score, team, class, pos, body)) = self.world.query_one_mut::<(&mut Life, &mut Score, &Team, &Class, &Position, &Body)>(target) else {
                return;
            };
            if matches!(*life, Life::Dead { .. }) {
                return;
            }
            *life = Life::Dead { timer: self.config.tuning.respawn_delay };
            score.deaths += 1;
            if def(class.0).force {
                score.force_points = 0; // a fallen Knight has to be earned again
            }
            (team.0, pos.0, body.z)
        };
        self.tickets[victim_team as usize] -= 1;
        // Snapshot assist candidates before we clear status on death path consumers.
        let assisters: Vec<Entity> = self
            .world
            .get::<&Status>(target)
            .map(|st| {
                st.hit_by
                    .iter()
                    .filter_map(|s| s.map(|(e, age)| (e, age)))
                    .filter(|(e, age)| *age <= self.config.tuning.assist_window && Some(*e) != source && *e != target)
                    .map(|(e, _)| e)
                    .collect()
            })
            .unwrap_or_default();

        let mut friendly = false;
        let mut force_ready_units: Vec<Entity> = Vec::new();
        if let Some(k) = source.filter(|k| *k != target) {
            let killer_is_force = self.world.get::<&Class>(k).map(|c| def(c.0).force).unwrap_or(false);
            if let Ok((kt, ks)) = self.world.query_one_mut::<(&Team, &mut Score)>(k) {
                if kt.0 != victim_team {
                    let before = ks.force_points;
                    ks.points += self.config.tuning.kill_points;
                    ks.force_points += self.config.tuning.force_kill_points;
                    ks.kills += 1;
                    if before < self.config.tuning.knight_unlock
                        && ks.force_points >= self.config.tuning.knight_unlock
                    {
                        force_ready_units.push(k);
                    }
                } else {
                    friendly = true;
                    ks.points = ks.points.saturating_sub(self.config.tuning.kill_points);
                    ks.force_points = ks.force_points.saturating_sub(self.config.tuning.force_kill_points);
                    ks.teamkills += 1;
                }
            }
            // Force users feed on enemy kills and are punished for teamkills.
            if killer_is_force {
                if !friendly {
                    if let Ok(mut hp) = self.world.get::<&mut Health>(k) {
                        hp.cur = (hp.cur + self.config.tuning.force_kill_heal).min(hp.max);
                    }
                } else {
                    // Self-damage for teamkill; can kill the Force user.
                    self.apply_damage_ex(k, self.config.tuning.force_teamkill_hurt, None, "Teamkill", false);
                }
            }
        }
        // Assists: anyone who damaged the victim recently (not the killer).
        if !friendly {
            for a in assisters {
                if let Ok((at, ascore)) = self.world.query_one_mut::<(&Team, &mut Score)>(a) {
                    if at.0 != victim_team {
                        let before = ascore.force_points;
                        ascore.points += self.config.tuning.assist_points;
                        ascore.force_points += self.config.tuning.force_assist_points;
                        ascore.assists += 1;
                        if before < self.config.tuning.knight_unlock
                            && ascore.force_points >= self.config.tuning.knight_unlock
                        {
                            force_ready_units.push(a);
                        }
                    }
                }
            }
        }
        for u in force_ready_units {
            self.events.push(Event::ForceReady { unit: u });
        }
        if self.config.drops {
            let packs = self.world.query::<&Pickup>().iter().count();
            if packs < self.config.tuning.max_pickups {
                for (kind, chance) in [(PickupKind::Health, self.config.tuning.drop_health_chance), (PickupKind::Ammo, self.config.tuning.drop_ammo_chance)] {
                    if self.rng.chance(chance) {
                        let at = vpos + Vec2::from_angle(self.rng.range(0.0, std::f32::consts::TAU)) * self.rng.range(0.2, 0.9);
                        let z = if self.map.circle_blocked_z(at, 0.3, vz) { vz } else { self.map.support_height(at, 0.3, vz) };
                        self.spawn_pickup(kind, at, z);
                    }
                }
            }
        }
        if self.world.get::<&Brain>(target).is_ok() {
            let (points, force) = self.world.get::<&Score>(target).map(|s| (s.points, s.force_points)).unwrap_or((0, 0));
            let next = self.choose_bot_class(victim_team, points, force);
            if let Ok(mut lo) = self.world.get::<&mut Loadout>(target) {
                lo.next = next;
            }
        }
        self.events.push(Event::Kill { killer: source, victim: target, weapon, friendly });
    }

    fn choose_bot_class(&mut self, team: u8, points: u32, force: u32) -> ClassId {
        let r = roster(team);
        let weights = [40.0, 20.0, 15.0, 15.0, 20.0, 20.0, 14.0];
        let avail: Vec<(ClassId, f32)> = r.iter().zip(weights).filter(|(c, _)| unlocked(**c, points, force)).map(|(c, w)| (*c, w)).collect();
        let total: f32 = avail.iter().map(|(_, w)| w).sum();
        let mut roll = self.rng.f32() * total;
        for (c, w) in &avail {
            if roll < *w {
                return *c;
            }
            roll -= w;
        }
        ClassId::Soldier
    }

    /// Owned post nearest the front line (most likely to be near the action), with some variety.
    fn pick_spawn_post(&mut self, team: u8) -> Option<usize> {
        let owned: Vec<usize> = (0..self.posts.len()).filter(|&i| self.posts[i].owner == Some(team)).collect();
        if owned.is_empty() {
            return None;
        }
        let front_dist = |i: usize| {
            (0..self.posts.len())
                .filter(|&j| self.posts[j].owner != Some(team))
                .map(|j| self.map.posts[i].pos.dist(self.map.posts[j].pos))
                .fold(f32::INFINITY, f32::min)
        };
        if self.rng.chance(0.6) {
            owned.iter().copied().min_by(|&a, &b| front_dist(a).total_cmp(&front_dist(b)))
        } else {
            Some(owned[self.rng.below(owned.len())])
        }
    }

    fn respawn_system(&mut self) {
        let mut ready: Vec<(Entity, u8, Option<usize>)> = Vec::new();
        for (e, (life, team, input)) in self.world.query_mut::<(&mut Life, &Team, &Input)>() {
            if let Life::Dead { timer } = life {
                *timer = (*timer - DT).max(0.0);
                if *timer <= 0.0 {
                    ready.push((e, team.0, input.spawn_post));
                }
            }
        }
        for (e, team, pref) in ready {
            let preferred = pref.filter(|&p| self.posts.get(p).map_or(false, |s| s.owner == Some(team)));
            let Some(post) = preferred.or_else(|| self.pick_spawn_post(team)) else { continue };
            let centre = self.map.posts[post].pos;
            // big teams need a wider deployment ring so nobody spawns on top of anybody
            let n = self.config.bots_per_team as f32;
            let ring_max = if n <= 16.0 { 4.0 } else { 3.5 + 0.55 * n.sqrt() };
            let mut pos = centre;
            for _ in 0..24 {
                let cand = centre + Vec2::from_angle(self.rng.range(0.0, std::f32::consts::TAU)) * self.rng.range(1.5, ring_max);
                if !self.map.circle_blocked(cand, self.config.tuning.unit_radius + 0.1) {
                    pos = cand;
                    break;
                }
            }
            let (next, points, force) = {
                let (lo, sc) = self.world.query_one_mut::<(&Loadout, &Score)>(e).expect("combatant");
                (lo.next, sc.points, sc.force_points)
            };
            let need = self.config.tuning.class_unlock(next);
            let unlocked_ok = if def(next).force { force >= need } else { points >= need };
            let class = if roster(team).contains(&next) && unlocked_ok { next } else { ClassId::Soldier };
            let d = def(class);
            let to_centre = (Vec2::new(self.map.w as f32, self.map.h as f32) * 0.5 - pos).angle();
            let z = self.map.terrain_at(pos);
            let (p, hp, c, life, cd, st, f, pt, bd, v) = self
                .world
                .query_one_mut::<(&mut Position, &mut Health, &mut Class, &mut Life, &mut Cooldowns, &mut Status, &mut Facing, &mut Pitch, &mut Body, &mut Velocity)>(e)
                .expect("combatant");
            *p = Position(pos);
            *hp = Health { cur: self.config.tuning.class_health(d.id), max: self.config.tuning.class_health(d.id) };
            *c = Class(class);
            *life = Life::Alive;
            *cd = Cooldowns::default();
            *st = Status::default();
            *f = Facing(to_centre);
            *pt = Pitch(0.0);
            *bd = Body { z, vz: 0.0, grounded: true };
            *v = Velocity(Vec2::ZERO);
            if let Ok(a) = self.world.query_one_mut::<&mut Ammo>(e) {
                *a = Ammo { clip: d.weapon.clip, reserve: d.weapon.reserve, reload: 0.0, grenades: d.grenades, supply: 0.0 };
            }
            let is_bot = if let Ok(mut b) = self.world.get::<&mut Brain>(e) {
                b.goal = None;
                b.target = None;
                b.think = 0.0;
                b.last_pos = pos;
                true
            } else {
                false
            };
            if is_bot && self.config.vehicles && self.rng.chance(self.config.tuning.bot_board_chance) {
                self.try_board(e, 9.0, true);
            }
        }
    }

    fn conquest_system(&mut self) {
        let mut occ = vec![[0u32; 2]; self.posts.len()];
        for (_, (pos, team, life)) in self.world.query::<(&Position, &Team, &Life)>().iter() {
            if matches!(life, Life::Alive) {
                for (i, def) in self.map.posts.iter().enumerate() {
                    if pos.0.dist(def.pos) < POST_RADIUS {
                        occ[i][team.0 as usize] += 1;
                    }
                }
            }
        }
        let mut captured: Vec<(usize, u8)> = Vec::new();
        for (i, post) in self.posts.iter_mut().enumerate() {
            post.occupants = occ[i];
            let diff = occ[i][0] as i32 - occ[i][1] as i32;
            if diff == 0 {
                continue;
            }
            let rate = self.config.tuning.capture_rate * diff.abs().min(4) as f32;
            let dir = if diff > 0 { -1.0 } else { 1.0 };
            post.control = (post.control + dir * rate * DT).clamp(-1.0, 1.0);
            match post.owner {
                Some(0) if post.control >= 0.0 => {
                    post.owner = None;
                    self.events.push(Event::PostNeutralized { post: i, previous: 0 });
                }
                Some(1) if post.control <= 0.0 => {
                    post.owner = None;
                    self.events.push(Event::PostNeutralized { post: i, previous: 1 });
                }
                None if post.control <= -1.0 => {
                    post.owner = Some(0);
                    captured.push((i, 0));
                }
                None if post.control >= 1.0 => {
                    post.owner = Some(1);
                    captured.push((i, 1));
                }
                _ => {}
            }
        }
        for (post, team) in captured {
            self.events.push(Event::PostCaptured { post, team });
            let centre = self.map.posts[post].pos;
            let mut force_ready = Vec::new();
            for (e, (pos, t, life, score)) in self.world.query_mut::<(&Position, &Team, &Life, &mut Score)>() {
                if t.0 == team && matches!(life, Life::Alive) && pos.0.dist(centre) < POST_RADIUS {
                    score.captures += 1;
                    score.points += self.config.tuning.capture_points;
                    let before = score.force_points;
                    score.force_points += self.config.tuning.force_capture_points;
                    if before < self.config.tuning.knight_unlock
                        && score.force_points >= self.config.tuning.knight_unlock
                    {
                        force_ready.push(e);
                    }
                }
            }
            for u in force_ready {
                self.events.push(Event::ForceReady { unit: u });
            }
        }
    }

    fn finish(&mut self, outcome: Outcome) {
        self.outcome = Some(outcome);
        self.events.push(Event::MatchEnded(outcome));
    }

    fn rules_system(&mut self) {
        let majority = self.posts.len() / 2 + 1;
        for team in 0..2usize {
            let owned = self.posts.iter().filter(|p| p.owner == Some(team as u8)).count();
            if owned >= majority {
                let victim = 1 - team;
                self.bleed[victim] += self.config.tuning.bleed_rate * (owned - majority + 1) as f32 * DT;
                if self.bleed[victim] >= 1.0 {
                    self.bleed[victim] -= 1.0;
                    self.tickets[victim] -= 1;
                }
            }
        }
        let [t0, t1] = self.tickets;
        if t0 <= 0 || t1 <= 0 {
            let winner = match t0.cmp(&t1) {
                std::cmp::Ordering::Greater => Some(0),
                std::cmp::Ordering::Less => Some(1),
                std::cmp::Ordering::Equal => None,
            };
            return self.finish(Outcome { winner, reason: EndReason::TicketsDepleted });
        }
        let holder = [0u8, 1].into_iter().find(|&t| self.posts.iter().all(|p| p.owner == Some(t)));
        match holder {
            Some(t) => {
                match &mut self.domination {
                    Some((team, secs)) if *team == t => *secs += DT,
                    _ => self.domination = Some((t, 0.0)),
                }
                if self.domination.map_or(false, |(_, s)| s >= self.config.domination_secs) {
                    return self.finish(Outcome { winner: Some(t), reason: EndReason::Domination });
                }
            }
            None => self.domination = None,
        }
        if self.time >= self.config.time_limit {
            let winner = match t0.cmp(&t1) {
                std::cmp::Ordering::Greater => Some(0),
                std::cmp::Ordering::Less => Some(1),
                std::cmp::Ordering::Equal => None,
            };
            self.finish(Outcome { winner, reason: EndReason::TimeLimit });
        }
    }
}

/// Radial damage with linear falloff (floor 20%), blocked by walls, no friendly fire
/// (pass `team = 255` to hurt everyone). Vehicles take `anti_armor` times the damage.
#[allow(clippy::too_many_arguments)]
fn explode(
    map: &Map,
    centre: Vec3,
    radius: f32,
    damage: f32,
    owner: Entity,
    team: u8,
    weapon: &'static str,
    anti_armor: f32,
    units: &[UnitSnap],
    vehicles: &[VehSnap],
    out: &mut DamageList,
    vout: &mut VehDamageList,
) {
    let from = centre + Vec3::new(0.0, 0.0, 0.4);
    for u in units {
        if u.team == team {
            continue;
        }
        let chest = Vec3::from_xy(u.pos, u.z + u.h * 0.55);
        let d = chest.dist(centre);
        if d <= radius && map.los3(from, chest) {
            out.push((u.e, damage * (1.0 - 0.8 * d / radius), Some(owner), weapon, false));
        }
    }
    for v in vehicles {
        if v.team == team {
            continue;
        }
        let surface = (Vec3::from_xy(v.pos, v.z + 1.0).dist(centre) - HOVER_TANK.radius).max(0.0);
        if surface <= radius {
            vout.push((v.e, damage * (1.0 - 0.8 * surface / radius) * anti_armor, Some(owner)));
        }
    }
}
