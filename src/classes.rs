//! Class roster. Data-driven: tuning a class means editing one row of `DEFS`.
//!
//! Each faction fields seven classes: four shared basics (Soldier, Heavy, Scout, Engineer),
//! two faction-specific specials unlocked by match points, and a Force Knight that is unlocked
//! with *force points* and must be re-earned after every death as one.
//! Every class has a right-click ability. All names here are original.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClassId {
    Soldier,
    Heavy,
    Scout,
    Engineer,
    // Concord specials
    Marshal,
    Vaulter,
    // Syndicate specials
    Warden,
    Stalker,
    /// Laser-sword Force user (Lumen Knight for Concord, Umbral Reaver for Syndicate).
    Knight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ability {
    None,
    /// Drops a proximity mine (max `MAX_MINES` alive per owner).
    Mine,
    /// Short burst of speed (can still shoot - unlike a roll).
    Dash,
    /// Takes 80% less damage for a short time.
    Shield,
    /// Hard to spot beyond close range for a short time.
    Cloak,
    /// Throws a frag grenade (limited stock, refilled at posts / ammo packs).
    Grenade,
    /// Faster fire and reload for a few seconds.
    Overdrive,
    /// Reveals nearby enemies to the whole team for a few seconds.
    Sensor,
    /// Nearby allies move faster and take less damage for a few seconds.
    Rally,
    /// Force Pull: yanks everything in a cone toward the user and drags projectiles in.
    ForcePull,
    /// Force Leap: a long, high jump.
    ForceLeap,
}

#[derive(Clone, Copy, Debug)]
pub struct WeaponDef {
    pub name: &'static str,
    pub damage: f32,
    /// Seconds between shots (or sword swings).
    pub cooldown: f32,
    /// Projectile speed, tiles/second.
    pub speed: f32,
    /// Max travel distance, tiles (reach for melee).
    pub range: f32,
    /// Half-angle of random spread, radians.
    pub spread: f32,
    /// Explosion radius in tiles (0 = direct hit only).
    pub splash: f32,
    pub pellets: u8,
    /// Rounds per magazine (0 = unlimited, no reloading).
    pub clip: u16,
    /// Spare rounds carried.
    pub reserve: u16,
    pub reload: f32,
    /// Melee weapons hit everything in a frontal arc instantly (not scaled by `DAMAGE_SCALE`).
    pub melee: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct ClassDef {
    pub id: ClassId,
    pub name: &'static str,
    pub health: f32,
    /// Tiles/second.
    pub speed: f32,
    pub weapon: WeaponDef,
    /// Right-click ability.
    pub ability: Ability,
    pub ability_cooldown: f32,
    /// Extra ability on the `G` key (force users only).
    pub ability2: Ability,
    pub ability2_cooldown: f32,
    /// Points needed before this class can be selected (0 = always available). Force classes
    /// count *force points*, which reset when you die as one.
    pub unlock: u32,
    pub force: bool,
    /// Grenades carried (only the Soldier's ability uses them).
    pub grenades: u8,
}

pub const MAX_MINES: usize = 4;

#[derive(Clone, Copy, Debug)]
pub struct VehicleDef {
    pub names: [&'static str; 2],
    pub health: f32,
    pub max_speed: f32,
    pub reverse_speed: f32,
    pub accel: f32,
    /// Hull turn rate, radians/second.
    pub turn_rate: f32,
    pub radius: f32,
    /// Hover height of the hull above the ground.
    pub hover: f32,
    pub weapon: WeaponDef,
    /// Seconds a wreck lingers before its pad rebuilds it.
    pub respawn: f32,
}

/// The only vehicle so far: a hover tank with a driver-aimed turret cannon.
pub const HOVER_TANK: VehicleDef = VehicleDef {
    names: ["Aegis Hover Tank", "Brute Hover Tank"],
    health: 600.0,
    max_speed: 11.0,
    reverse_speed: 5.0,
    accel: 9.0,
    turn_rate: 1.7,
    radius: 1.5,
    hover: 0.8,
    weapon: WeaponDef { name: "Tank Cannon", damage: 80.0, cooldown: 1.3, speed: 45.0, range: 60.0, spread: 0.01, splash: 3.5, pellets: 1, clip: 0, reserve: 0, reload: 0.0, melee: false },
    respawn: 35.0,
};
pub const DASH_TIME: f32 = 0.3;
pub const SHIELD_TIME: f32 = 2.5;
pub const CLOAK_TIME: f32 = 5.0;
pub const OVERDRIVE_TIME: f32 = 6.0;
pub const SENSOR_TIME: f32 = 6.0;
pub const SENSOR_RANGE: f32 = 45.0;
pub const RALLY_TIME: f32 = 6.0;
pub const RALLY_RANGE: f32 = 14.0;

/// Roll / dodge (F). You cannot shoot, reload or throw while rolling.
pub const ROLL_TIME: f32 = 0.5;
pub const ROLL_SPEED: f32 = 9.5;
pub const ROLL_COOLDOWN: f32 = 2.6;
/// Hit-box height while rolling (head-high shots pass over).
pub const ROLL_HEIGHT: f32 = 0.9;

pub const GRENADE_SPEED: f32 = 20.0;
pub const GRENADE_GRAVITY: f32 = 20.0;
pub const GRENADE_FUSE: f32 = 2.2;
pub const GRENADE_DAMAGE: f32 = 140.0;
pub const GRENADE_RADIUS: f32 = 4.2;
/// Extra upward angle added to a throw (radians), so a level aim lobs it slightly up.
pub const GRENADE_LOFT: f32 = 0.12;

pub const FORCE_PUSH_RANGE: f32 = 9.0;
/// Half-angle of the push cone.
pub const FORCE_PUSH_ARC: f32 = 1.2;
pub const FORCE_PUSH_SPEED: f32 = 16.0;
pub const FORCE_PUSH_DAMAGE: f32 = 12.0;
pub const FORCE_LEAP_SPEED: f32 = 11.0;
pub const FORCE_LEAP_VZ: f32 = 12.0;
/// Frontal arc (half-angle) in which a Knight deflects bolts, and the chance to do so.
pub const DEFLECT_ARC: f32 = 1.3;
pub const DEFLECT_CHANCE: f32 = 0.35;
/// Health a Force user regenerates on an enemy kill / loses on a teamkill.
pub const FORCE_KILL_HEAL: f32 = 45.0;
pub const FORCE_TEAMKILL_HURT: f32 = 70.0;
/// Half-angle of a sword swing.
pub const SWORD_ARC: f32 = 1.25;

/// Force points needed to field a Knight.
pub const KNIGHT_UNLOCK: u32 = 15;

const fn w(name: &'static str, damage: f32, cooldown: f32, speed: f32, range: f32, spread: f32, splash: f32, pellets: u8, clip: u16, reserve: u16, reload: f32) -> WeaponDef {
    WeaponDef { name, damage, cooldown, speed, range, spread, splash, pellets, clip, reserve, reload, melee: false }
}

const fn sword(name: &'static str, damage: f32, cooldown: f32, reach: f32) -> WeaponDef {
    WeaponDef { name, damage, cooldown, speed: 0.0, range: reach, spread: 0.0, splash: 0.0, pellets: 1, clip: 0, reserve: 0, reload: 0.0, melee: true }
}

#[allow(clippy::too_many_arguments)]
const fn c(id: ClassId, name: &'static str, health: f32, speed: f32, weapon: WeaponDef, ability: Ability, ability_cooldown: f32, unlock: u32, grenades: u8) -> ClassDef {
    ClassDef { id, name, health, speed, weapon, ability, ability_cooldown, ability2: Ability::None, ability2_cooldown: 0.0, unlock, force: false, grenades }
}

// Order must match the `ClassId` discriminants.
static DEFS: [ClassDef; 9] = [
    c(ClassId::Soldier, "Soldier", 100.0, 7.0, w("Pulse Rifle", 9.0, 0.16, 45.0, 26.0, 0.03, 0.0, 1, 30, 120, 1.9), Ability::Grenade, 1.2, 0, 3),
    c(ClassId::Heavy, "Heavy", 130.0, 5.5, w("Rocket Launcher", 60.0, 1.6, 24.0, 32.0, 0.01, 3.5, 1, 2, 10, 2.6), Ability::Overdrive, 18.0, 0, 0),
    c(ClassId::Scout, "Scout", 70.0, 7.5, w("Long Rifle", 45.0, 1.3, 100.0, 48.0, 0.004, 0.0, 1, 5, 30, 2.2), Ability::Sensor, 14.0, 0, 0),
    c(ClassId::Engineer, "Engineer", 100.0, 7.0, w("Scatter Carbine", 6.0, 0.45, 40.0, 16.0, 0.12, 0.0, 3, 8, 48, 2.4), Ability::Mine, 3.0, 0, 0),
    c(ClassId::Marshal, "Marshal", 150.0, 7.0, w("Repeater", 9.0, 0.11, 48.0, 28.0, 0.035, 0.0, 1, 45, 180, 2.6), Ability::Rally, 18.0, 20, 0),
    c(ClassId::Vaulter, "Vaulter", 110.0, 8.0, w("Burst Pistols", 9.0, 0.14, 45.0, 22.0, 0.05, 0.0, 1, 24, 120, 1.6), Ability::Dash, 4.0, 40, 0),
    c(ClassId::Warden, "Warden", 175.0, 5.0, w("Twin Blaster", 5.0, 0.09, 42.0, 24.0, 0.06, 0.0, 1, 60, 240, 3.0), Ability::Shield, 12.0, 20, 0),
    c(ClassId::Stalker, "Stalker", 95.0, 8.0, w("Silent Carbine", 19.0, 0.35, 60.0, 30.0, 0.015, 0.0, 1, 14, 70, 1.8), Ability::Cloak, 10.0, 40, 0),
    ClassDef {
        id: ClassId::Knight,
        name: "Knight",
        health: 280.0,
        speed: 8.0,
        weapon: sword("Laser Sword", 100.0, 0.5, 2.6),
        ability: Ability::ForcePull,
        ability_cooldown: 7.0,
        ability2: Ability::ForceLeap,
        ability2_cooldown: 6.0,
        unlock: KNIGHT_UNLOCK,
        force: true,
        grenades: 0,
    },
];

pub fn def(id: ClassId) -> &'static ClassDef {
    &DEFS[id as usize]
}

/// Display name, which differs per faction for the Knight.
pub fn class_name(id: ClassId, team: u8) -> &'static str {
    match (id, team) {
        (ClassId::Knight, 0) => "Lumen Knight",
        (ClassId::Knight, _) => "Umbral Reaver",
        _ => def(id).name,
    }
}

/// Can a unit with these scores field this class? Force classes use force points.
pub fn unlocked(id: ClassId, points: u32, force_points: u32) -> bool {
    let d = def(id);
    if d.force {
        force_points >= d.unlock
    } else {
        points >= d.unlock
    }
}

/// The seven classes a team can field, in selection order (4 basics, 2 specials, the Knight).
pub fn roster(team: u8) -> [ClassId; 7] {
    use ClassId::*;
    if team == 0 {
        [Soldier, Heavy, Scout, Engineer, Marshal, Vaulter, Knight]
    } else {
        [Soldier, Heavy, Scout, Engineer, Warden, Stalker, Knight]
    }
}

pub const TEAM_NAMES: [&str; 2] = ["Concord", "Syndicate"];
pub const TEAM_TAGS: [&str; 2] = ["CON", "SYN"];

const RANKS: [(u32, &str); 8] = [
    (0, "Private"),
    (10, "Corporal"),
    (25, "Sergeant"),
    (45, "Lieutenant"),
    (70, "Captain"),
    (100, "Major"),
    (140, "Colonel"),
    (190, "General"),
];

pub fn rank_name(points: u32) -> &'static str {
    RANKS.iter().rev().find(|(t, _)| points >= *t).map_or("Private", |(_, n)| *n)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [ClassId; 9] = [ClassId::Soldier, ClassId::Heavy, ClassId::Scout, ClassId::Engineer, ClassId::Marshal, ClassId::Vaulter, ClassId::Warden, ClassId::Stalker, ClassId::Knight];

    #[test]
    fn defs_match_enum_order() {
        for id in ALL {
            assert_eq!(def(id).id, id);
        }
    }

    #[test]
    fn each_team_has_four_basics_two_specials_and_a_knight() {
        for team in 0..2 {
            let r = roster(team);
            assert_eq!(r.iter().filter(|c| def(**c).unlock == 0).count(), 4);
            assert_eq!(r.iter().filter(|c| def(**c).unlock > 0 && !def(**c).force).count(), 2);
            assert_eq!(r.iter().filter(|c| def(**c).force).count(), 1);
        }
    }

    #[test]
    fn every_class_has_a_right_click_ability() {
        for id in ALL {
            assert_ne!(def(id).ability, Ability::None, "{:?}", id);
            assert!(def(id).ability_cooldown > 0.0);
        }
    }

    #[test]
    fn guns_have_magazines_swords_do_not() {
        for id in ALL {
            let d = def(id);
            if d.weapon.melee {
                assert_eq!(d.weapon.clip, 0);
            } else {
                assert!(d.weapon.clip > 0 && d.weapon.reserve >= d.weapon.clip && d.weapon.reload > 0.5, "{:?}", id);
            }
        }
    }

    #[test]
    fn force_classes_unlock_on_force_points_not_match_points() {
        assert!(!unlocked(ClassId::Knight, 9999, 0));
        assert!(unlocked(ClassId::Knight, 0, KNIGHT_UNLOCK));
        assert!(unlocked(ClassId::Marshal, 20, 0));
        assert!(!unlocked(ClassId::Marshal, 19, 9999));
    }

    #[test]
    fn ranks_progress() {
        assert_eq!(rank_name(0), "Private");
        assert_eq!(rank_name(30), "Sergeant");
        assert_eq!(rank_name(9999), "General");
    }
}
