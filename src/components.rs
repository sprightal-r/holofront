//! ECS components. Plain data only - all behaviour lives in systems (see `game.rs`, `ai.rs`).

use crate::classes::ClassId;
use crate::math::Vec2;
use hecs::Entity;

#[derive(Clone, Copy, Debug)]
pub struct Position(pub Vec2);
#[derive(Clone, Copy, Debug)]
pub struct Velocity(pub Vec2);
/// Aim direction in radians.
#[derive(Clone, Copy, Debug)]
pub struct Facing(pub f32);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Team(pub u8);
#[derive(Clone, Copy, Debug)]
pub struct Health {
    pub cur: f32,
    pub max: f32,
}
/// The class this unit is currently playing.
#[derive(Clone, Copy, Debug)]
pub struct Class(pub ClassId);
/// The class this unit will pick on its next spawn.
#[derive(Clone, Copy, Debug)]
pub struct Loadout {
    pub next: ClassId,
}
/// Vertical state. `z` is the height of the feet (units) or of the entity (projectiles/mines).
#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub z: f32,
    pub vz: f32,
    pub grounded: bool,
}
/// Look elevation in radians, positive = up.
#[derive(Clone, Copy, Debug)]
pub struct Pitch(pub f32);

/// Combatants persist across deaths (so scores and brains survive); only `Life` flips.
/// `Seated` units are inside a vehicle: not targetable, not capturing, not moving on foot.
#[derive(Clone, Copy, Debug)]
pub enum Life {
    Alive,
    Seated { vehicle: Entity },
    Dead { timer: f32 },
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Cooldowns {
    pub weapon: f32,
    pub ability: f32,
    pub ability2: f32,
    pub roll: f32,
    /// Edge detectors: the sim acts on a button's rising edge, never on repeated frames.
    pub use_latch: bool,
    pub roll_latch: bool,
    pub reload_latch: bool,
    pub ability_latch: bool,
    pub ability2_latch: bool,
}
/// Remaining seconds of timed ability effects.
#[derive(Clone, Copy, Debug, Default)]
pub struct Status {
    pub dash: f32,
    pub shield: f32,
    pub cloak: f32,
    /// > 0 while rolling; `roll_dir` is the (unit) direction of the roll.
    pub roll: f32,
    pub roll_dir: Vec2,
    pub overdrive: f32,
    pub rally: f32,
    /// Revealed by a sensor pulse (seconds remaining). Only `spotted_by` can see them.
    pub spotted: f32,
    /// Which unit's sensor marked this target (self-only vision; not shared with team).
    pub spotted_by: Option<Entity>,
    /// Knockback velocity (Force Push), decays quickly.
    pub impulse: Vec2,
    /// > 0 shortly after a sword swing (drives the animation and a stronger deflect).
    pub swing: f32,
    /// > 0 shortly after deflecting a bolt (flash).
    pub deflected: f32,
    /// Recent damagers for assist credit: (attacker, seconds since hit). Empty slots are None.
    pub hit_by: [Option<(Entity, f32)>; 4],
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Score {
    pub points: u32,
    pub kills: u32,
    pub deaths: u32,
    pub captures: u32,
    /// Points that unlock Force classes; reset to 0 whenever the unit dies as one.
    pub force_points: u32,
    pub teamkills: u32,
    pub assists: u32,
}

/// Magazine, spare rounds, grenades. Melee classes carry no rounds (clip 0 = unlimited).
#[derive(Clone, Copy, Debug, Default)]
pub struct Ammo {
    pub clip: u16,
    pub reserve: u16,
    /// Seconds of reloading left (0 = not reloading).
    pub reload: f32,
    pub grenades: u8,
    /// Timer for slow resupply while standing in an owned command post.
    pub supply: f32,
}
#[derive(Clone, Debug)]
pub struct Callsign(pub String);

/// The single control interface: human input and bot AI both write this, and the same
/// control system consumes it - so bots can never "cheat" with different mechanics.
#[derive(Clone, Copy, Debug, Default)]
pub struct Input {
    /// Desired movement, magnitude <= 1.
    pub move_dir: Vec2,
    /// Yaw in radians (0 = +x).
    pub aim: f32,
    /// Look elevation in radians, positive = up.
    pub pitch: f32,
    pub fire: bool,
    /// Right-click class ability.
    pub ability: bool,
    /// Second ability key (`G`): Force Leap.
    pub ability2: bool,
    pub jump: bool,
    /// Roll / dodge (`F`).
    pub roll: bool,
    pub reload: bool,
    /// Force-user block (hold middle mouse): 100% frontal bolt deflect while held.
    pub block: bool,
    /// Enter / leave a vehicle (acts on the rising edge).
    pub interact: bool,
    /// Vehicle driving: -1..1 forward/back and left/right.
    pub throttle: f32,
    pub steer: f32,
    /// Preferred spawn post index while dead (None = automatic front-line choice).
    pub spawn_post: Option<usize>,
}

/// Marker for the human-controlled unit.
#[derive(Clone, Copy, Debug)]
pub struct Player;

#[derive(Clone, Debug)]
pub struct Brain {
    pub goal: Option<usize>,
    pub target: Option<Entity>,
    pub think: f32,
    pub goal_timer: f32,
    pub strafe: f32,
    pub strafe_timer: f32,
    /// 0..1, scales aim error and turn speed.
    pub skill: f32,
    /// Seconds before the bot may fire after (re)acquiring a target.
    pub react: f32,
    pub bursting: bool,
    pub burst: f32,
    pub stuck_check: f32,
    pub last_pos: Vec2,
    pub unstuck: f32,
    pub unstuck_dir: Vec2,
    /// Health at the previous tick, to notice damage.
    pub last_hp: f32,
    /// > 0 shortly after taking damage.
    pub hurt: f32,
    /// Where an enemy was last seen, and how long ago (seconds).
    pub seen_pos: Vec2,
    pub seen_age: f32,
    /// > 0 while lining up a grenade throw at `throw_at`.
    pub throw_t: f32,
    pub throw_at: Vec2,
    /// Heading to an owned post to restock ammo.
    pub resupply: bool,
    /// A nearby pack the bot is walking to.
    pub pack: Option<Vec2>,
    /// Previous move vector for smoothing (reduces frantic left-right jitter).
    pub prev_mv: Vec2,
}

#[derive(Clone, Copy, Debug)]
pub struct Projectile {
    pub owner: Entity,
    pub team: u8,
    pub damage: f32,
    pub splash: f32,
    pub ttl: f32,
    pub weapon: &'static str,
    /// Damage multiplier against vehicles (rockets and cannon shells are good at it).
    pub anti_armor: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Mine {
    pub owner: Entity,
    pub team: u8,
    /// Seconds until armed.
    pub arm: f32,
}

/// A drivable hover tank. The driver's `Input` steers it and aims the turret.
#[derive(Clone, Copy, Debug)]
pub struct Vehicle {
    pub team: u8,
    pub hp: f32,
    pub max_hp: f32,
    pub heading: f32,
    pub speed: f32,
    pub turret_yaw: f32,
    pub turret_pitch: f32,
    pub cooldown: f32,
    pub driver: Option<Entity>,
    /// > 0 while a burnt-out wreck waiting to be rebuilt.
    pub wreck: f32,
    /// Index of the spawn pad this vehicle belongs to.
    pub pad: usize,
}

/// A grenade in flight (arcs, bounces, explodes when the fuse runs out).
#[derive(Clone, Copy, Debug)]
pub struct Grenade {
    pub owner: Entity,
    pub team: u8,
    pub fuse: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickupKind {
    Health,
    Ammo,
}

/// A health or ammo pack dropped by a dead unit; run over it to collect.
#[derive(Clone, Copy, Debug)]
pub struct Pickup {
    pub kind: PickupKind,
    pub ttl: f32,
}
