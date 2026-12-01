//! All gameplay numbers live here so they can be listed and overridden at runtime.
//!
//! Preferred control is a **tuning file** (`key=value` lines, `#` comments):
//!
//! ```text
//! cargo run --release --bin sim -- --write-tuning tuning.txt   # dump defaults
//! # edit tuning.txt, then:
//! cargo run --release --features viewer --bin play -- --tuning tuning.txt
//! # or just place tuning.txt in the working directory (auto-loaded)
//! cargo run --release --bin sim -- --list-tuning
//! cargo run --release --bin play -- --set damage_scale=0.6   # overrides file
//! ```

use crate::classes::ClassId;

/// Every knob the simulation reads. Defaults match the previous hard-coded constants.
#[derive(Clone, Debug)]
pub struct Tuning {
    // ---- time / body ----
    pub unit_radius: f32,
    pub unit_height: f32,
    pub eye_height: f32,
    pub chest_height: f32,
    pub gravity: f32,
    pub jump_speed: f32,
    pub headshot_height: f32,
    pub headshot_mult: f32,

    // ---- combat global ----
    /// Multiplies weapon, rocket, grenade and mine damage.
    pub damage_scale: f32,
    pub kill_points: u32,
    pub vehicle_kill_points: u32,
    pub capture_points: u32,
    /// Force points awarded for an enemy kill.
    pub force_kill_points: u32,
    /// Force points awarded for an assist on an enemy kill.
    pub force_assist_points: u32,
    /// Force points awarded when you help capture a post.
    pub force_capture_points: u32,
    /// Match points awarded for an assist.
    pub assist_points: u32,
    /// Seconds after dealing damage that you still count as an assister.
    pub assist_window: f32,
    pub respawn_delay: f32,

    // ---- pickups ----
    pub pickup_ttl: f32,
    pub pickup_radius: f32,
    pub health_pack_hp: f32,
    pub drop_health_chance: f32,
    pub drop_ammo_chance: f32,
    pub max_pickups: usize,

    // ---- mines ----
    pub max_mines: usize,
    pub mine_arm_time: f32,
    pub mine_trigger: f32,
    pub mine_damage: f32,
    pub mine_splash: f32,

    // ---- conquest ----
    pub bleed_rate: f32,
    pub capture_rate: f32,
    pub domination_secs: f32,

    // ---- vehicles ----
    pub vehicle_build_time: f32,
    pub bot_board_chance: f32,
    pub tank_health: f32,
    pub tank_speed: f32,
    pub tank_turn: f32,
    pub tank_radius: f32,
    pub tank_hover: f32,
    pub tank_cannon_damage: f32,
    pub tank_cannon_cooldown: f32,
    pub tank_cannon_speed: f32,
    pub tank_cannon_range: f32,
    pub tank_cannon_splash: f32,
    pub vehicle_explosion_damage: f32,
    pub vehicle_explosion_radius: f32,
    pub vehicle_rebuild_time: f32,

    // ---- movement abilities ----
    pub dash_time: f32,
    pub shield_time: f32,
    pub cloak_time: f32,
    pub overdrive_time: f32,
    pub sensor_time: f32,
    pub sensor_range: f32,
    pub rally_time: f32,
    pub rally_range: f32,
    pub roll_time: f32,
    pub roll_speed: f32,
    pub roll_cooldown: f32,
    pub roll_height: f32,

    // ---- grenade ----
    pub grenade_speed: f32,
    pub grenade_gravity: f32,
    pub grenade_fuse: f32,
    pub grenade_damage: f32,
    pub grenade_radius: f32,
    pub grenade_loft: f32,

    // ---- force user ----
    pub force_pull_range: f32,
    pub force_pull_arc: f32,
    pub force_pull_speed: f32,
    pub force_pull_damage: f32,
    pub force_leap_speed: f32,
    pub force_leap_vz: f32,
    pub deflect_arc: f32,
    pub deflect_chance: f32,
    pub deflect_chance_swing: f32,
    pub force_kill_heal: f32,
    pub force_teamkill_hurt: f32,
    pub sword_arc: f32,
    pub sword_damage: f32,
    pub sword_cooldown: f32,
    pub sword_reach: f32,
    pub knight_unlock: u32,
    pub knight_health: f32,
    pub knight_speed: f32,
    pub force_pull_cooldown: f32,
    pub force_leap_cooldown: f32,

    // ---- per-class health (indexed by ClassId discriminant; Knight also has knight_health) ----
    pub soldier_health: f32,
    pub heavy_health: f32,
    pub scout_health: f32,
    pub engineer_health: f32,
    pub marshal_health: f32,
    pub vaulter_health: f32,
    pub warden_health: f32,
    pub stalker_health: f32,

    // ---- per-class speed ----
    pub soldier_speed: f32,
    pub heavy_speed: f32,
    pub scout_speed: f32,
    pub engineer_speed: f32,
    pub marshal_speed: f32,
    pub vaulter_speed: f32,
    pub warden_speed: f32,
    pub stalker_speed: f32,

    // ---- per-class unlock (match points; knight uses knight_unlock force points) ----
    pub marshal_unlock: u32,
    pub vaulter_unlock: u32,
    pub warden_unlock: u32,
    pub stalker_unlock: u32,

    // ---- weapon damage multipliers (on top of table + damage_scale) ----
    pub soldier_damage_mult: f32,
    pub heavy_damage_mult: f32,
    pub scout_damage_mult: f32,
    pub engineer_damage_mult: f32,
    pub marshal_damage_mult: f32,
    pub vaulter_damage_mult: f32,
    pub warden_damage_mult: f32,
    pub stalker_damage_mult: f32,
    pub knight_damage_mult: f32,

    // ---- weapon cadence multipliers (<1 = faster) ----
    pub soldier_rof_mult: f32,
    pub heavy_rof_mult: f32,
    pub scout_rof_mult: f32,
    pub engineer_rof_mult: f32,
    pub marshal_rof_mult: f32,
    pub vaulter_rof_mult: f32,
    pub warden_rof_mult: f32,
    pub stalker_rof_mult: f32,
    pub knight_rof_mult: f32,

    // ---- ability cooldowns (seconds) ----
    pub grenade_cooldown: f32,
    pub overdrive_cooldown: f32,
    pub sensor_cooldown: f32,
    pub mine_cooldown: f32,
    pub rally_cooldown: f32,
    pub dash_cooldown: f32,
    pub shield_cooldown: f32,
    pub cloak_cooldown: f32,

    // ---- bot AI ----
    pub bot_skill_min: f32,
    pub bot_skill_max: f32,
    pub bot_react_min: f32,
    pub bot_react_max: f32,

    // ---- supply / posts ----
    pub post_resupply_rate: f32,
    pub shield_damage_factor: f32,

    // ---- control feel / responsiveness ----
    /// How fast horizontal velocity reaches the stick target (1/s). High = snappy (100≈instant).
    pub move_accel: f32,
    /// Extra deceleration when no move input on the ground (1/s).
    pub move_friction: f32,
    /// Fraction of move_accel applied while airborne (0..1).
    pub air_control: f32,
    /// Speed multiplier while dashing.
    pub dash_speed_mult: f32,
    /// Speed multiplier while under Rally.
    pub rally_speed_mult: f32,
    /// Overdrive multiplies weapon cooldown by this (<1 = faster).
    pub overdrive_rof_mult: f32,
    /// Overdrive multiplies reload duration by this.
    pub overdrive_reload_mult: f32,
    /// Cooldown after a dry-fire click (empty mag).
    pub dry_fire_cooldown: f32,
    /// Sword swing pose duration (visual + stronger deflect window).
    pub sword_swing_time: f32,
    /// How fast knockback impulse decays (1/s).
    pub impulse_decay: f32,

    // ---- look / camera (viewer) ----
    /// Base mouse radians per pixel at sens=1.
    pub mouse_sens_base: f32,
    /// Pitch clamp in radians (~1.45 ≈ 83°).
    pub pitch_limit: f32,
    /// Zoom blend rate (higher = snappier scope in/out).
    pub zoom_rate: f32,
    /// FOV scale when fully zoomed (final fov = fov * (1 - zoom_fov_factor * zoom)).
    pub zoom_fov_factor: f32,
    /// Mouse sens scale when fully zoomed (1 - zoom_sens_scale * zoom).
    pub zoom_sens_scale: f32,
    /// Viewmodel walk bob frequency scale.
    pub view_bob_rate: f32,
    /// Third-person camera distance.
    pub third_person_dist: f32,
    /// Third-person shoulder offset.
    pub third_person_shoulder: f32,
    /// Death-cam orbit speed (rad/s).
    pub death_orbit_speed: f32,
    /// Eye height while rolling (lower = more ducked).
    pub roll_eye_height: f32,
    /// Max simulation steps drained per rendered frame.
    pub max_sim_steps: u32,
    /// Vehicle throttle response (1/s toward stick).
    pub vehicle_accel: f32,
    /// Vehicle yaw turn rate scale.
    pub vehicle_turn_mult: f32,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            unit_radius: 0.4,
            unit_height: 1.8,
            eye_height: 1.65,
            chest_height: 1.0,
            gravity: 20.0,
            jump_speed: 6.5,
            headshot_height: 1.45,
            headshot_mult: 2.5,

            damage_scale: 0.5,
            kill_points: 5,
            vehicle_kill_points: 10,
            capture_points: 10,
            force_kill_points: 5,
            force_assist_points: 3,
            force_capture_points: 3,
            assist_points: 2,
            assist_window: 6.0,
            respawn_delay: 5.0,

            pickup_ttl: 40.0,
            pickup_radius: 1.1,
            health_pack_hp: 45.0,
            drop_health_chance: 0.30,
            drop_ammo_chance: 0.35,
            max_pickups: 160,

            max_mines: 4,
            mine_arm_time: 1.0,
            mine_trigger: 1.3,
            mine_damage: 90.0,
            mine_splash: 3.5,

            bleed_rate: 0.1,
            capture_rate: 0.08,
            domination_secs: 30.0,

            vehicle_build_time: 12.0,
            bot_board_chance: 0.5,
            tank_health: 600.0,
            tank_speed: 11.0,
            tank_turn: 1.8,
            tank_radius: 1.6,
            tank_hover: 0.55,
            tank_cannon_damage: 55.0,
            tank_cannon_cooldown: 1.1,
            tank_cannon_speed: 40.0,
            tank_cannon_range: 55.0,
            tank_cannon_splash: 2.8,
            vehicle_explosion_damage: 120.0,
            vehicle_explosion_radius: 5.0,
            vehicle_rebuild_time: 35.0,

            dash_time: 0.3,
            shield_time: 2.5,
            cloak_time: 5.0,
            overdrive_time: 6.0,
            sensor_time: 6.0,
            sensor_range: 45.0,
            rally_time: 6.0,
            rally_range: 14.0,
            roll_time: 0.5,
            roll_speed: 9.5,
            roll_cooldown: 2.6,
            roll_height: 0.9,

            grenade_speed: 20.0,
            grenade_gravity: 20.0,
            grenade_fuse: 2.2,
            grenade_damage: 140.0,
            grenade_radius: 4.2,
            grenade_loft: 0.12,

            force_pull_range: 9.0,
            force_pull_arc: 1.2,
            force_pull_speed: 16.0,
            force_pull_damage: 20.0,
            force_leap_speed: 11.0,
            force_leap_vz: 12.0,
            deflect_arc: 1.3,
            deflect_chance: 0.35,
            deflect_chance_swing: 0.8,
            force_kill_heal: 45.0,
            force_teamkill_hurt: 70.0,
            sword_arc: 1.25,
            sword_damage: 100.0,
            sword_cooldown: 0.5,
            sword_reach: 2.6,
            knight_unlock: 15,
            knight_health: 280.0,
            knight_speed: 8.0,
            force_pull_cooldown: 7.0,
            force_leap_cooldown: 6.0,

            soldier_health: 100.0,
            heavy_health: 130.0,
            scout_health: 70.0,
            engineer_health: 100.0,
            marshal_health: 150.0,
            vaulter_health: 110.0,
            warden_health: 175.0,
            stalker_health: 95.0,

            soldier_speed: 7.0,
            heavy_speed: 5.5,
            scout_speed: 7.5,
            engineer_speed: 7.0,
            marshal_speed: 7.0,
            vaulter_speed: 8.0,
            warden_speed: 5.0,
            stalker_speed: 8.0,

            marshal_unlock: 20,
            vaulter_unlock: 40,
            warden_unlock: 20,
            stalker_unlock: 40,

            soldier_damage_mult: 1.0,
            heavy_damage_mult: 1.0,
            scout_damage_mult: 1.0,
            engineer_damage_mult: 1.0,
            marshal_damage_mult: 1.0,
            vaulter_damage_mult: 1.0,
            warden_damage_mult: 1.0,
            stalker_damage_mult: 1.0,
            knight_damage_mult: 1.0,

            soldier_rof_mult: 1.0,
            heavy_rof_mult: 1.0,
            scout_rof_mult: 1.0,
            engineer_rof_mult: 1.0,
            marshal_rof_mult: 1.0,
            vaulter_rof_mult: 1.0,
            warden_rof_mult: 1.0,
            stalker_rof_mult: 1.0,
            knight_rof_mult: 1.0,

            grenade_cooldown: 1.2,
            overdrive_cooldown: 18.0,
            sensor_cooldown: 14.0,
            mine_cooldown: 3.0,
            rally_cooldown: 18.0,
            dash_cooldown: 4.0,
            shield_cooldown: 12.0,
            cloak_cooldown: 10.0,

            bot_skill_min: 0.45,
            bot_skill_max: 0.85,
            bot_react_min: 0.0,
            bot_react_max: 0.0,

            post_resupply_rate: 1.0,
            shield_damage_factor: 0.2,

            move_accel: 80.0,
            move_friction: 20.0,
            air_control: 0.55,
            dash_speed_mult: 3.0,
            rally_speed_mult: 1.25,
            overdrive_rof_mult: 0.55,
            overdrive_reload_mult: 0.5,
            dry_fire_cooldown: 0.35,
            sword_swing_time: 0.35,
            impulse_decay: 8.0,

            mouse_sens_base: 0.0022,
            pitch_limit: 1.45,
            zoom_rate: 14.0,
            zoom_fov_factor: 0.67,
            zoom_sens_scale: 0.75,
            view_bob_rate: 9.0,
            third_person_dist: 3.8,
            third_person_shoulder: 0.55,
            death_orbit_speed: 0.35,
            roll_eye_height: 0.8,
            max_sim_steps: 6,
            vehicle_accel: 1.0,
            vehicle_turn_mult: 1.0,
        }
    }
}

impl Tuning {
    pub fn class_health(&self, id: ClassId) -> f32 {
        match id {
            ClassId::Soldier => self.soldier_health,
            ClassId::Heavy => self.heavy_health,
            ClassId::Scout => self.scout_health,
            ClassId::Engineer => self.engineer_health,
            ClassId::Marshal => self.marshal_health,
            ClassId::Vaulter => self.vaulter_health,
            ClassId::Warden => self.warden_health,
            ClassId::Stalker => self.stalker_health,
            ClassId::Knight => self.knight_health,
        }
    }

    pub fn class_speed(&self, id: ClassId) -> f32 {
        match id {
            ClassId::Soldier => self.soldier_speed,
            ClassId::Heavy => self.heavy_speed,
            ClassId::Scout => self.scout_speed,
            ClassId::Engineer => self.engineer_speed,
            ClassId::Marshal => self.marshal_speed,
            ClassId::Vaulter => self.vaulter_speed,
            ClassId::Warden => self.warden_speed,
            ClassId::Stalker => self.stalker_speed,
            ClassId::Knight => self.knight_speed,
        }
    }

    pub fn class_unlock(&self, id: ClassId) -> u32 {
        match id {
            ClassId::Soldier | ClassId::Heavy | ClassId::Scout | ClassId::Engineer => 0,
            ClassId::Marshal => self.marshal_unlock,
            ClassId::Vaulter => self.vaulter_unlock,
            ClassId::Warden => self.warden_unlock,
            ClassId::Stalker => self.stalker_unlock,
            ClassId::Knight => self.knight_unlock,
        }
    }

    pub fn damage_mult(&self, id: ClassId) -> f32 {
        match id {
            ClassId::Soldier => self.soldier_damage_mult,
            ClassId::Heavy => self.heavy_damage_mult,
            ClassId::Scout => self.scout_damage_mult,
            ClassId::Engineer => self.engineer_damage_mult,
            ClassId::Marshal => self.marshal_damage_mult,
            ClassId::Vaulter => self.vaulter_damage_mult,
            ClassId::Warden => self.warden_damage_mult,
            ClassId::Stalker => self.stalker_damage_mult,
            ClassId::Knight => self.knight_damage_mult,
        }
    }

    pub fn rof_mult(&self, id: ClassId) -> f32 {
        match id {
            ClassId::Soldier => self.soldier_rof_mult,
            ClassId::Heavy => self.heavy_rof_mult,
            ClassId::Scout => self.scout_rof_mult,
            ClassId::Engineer => self.engineer_rof_mult,
            ClassId::Marshal => self.marshal_rof_mult,
            ClassId::Vaulter => self.vaulter_rof_mult,
            ClassId::Warden => self.warden_rof_mult,
            ClassId::Stalker => self.stalker_rof_mult,
            ClassId::Knight => self.knight_rof_mult,
        }
    }

    /// Effective projectile/melee damage after global and per-class scales.
    pub fn scaled_damage(&self, id: ClassId, base: f32) -> f32 {
        base * self.damage_scale * self.damage_mult(id)
    }

    /// Effective weapon cooldown (seconds between shots).
    pub fn scaled_cooldown(&self, id: ClassId, base: f32) -> f32 {
        (base * self.rof_mult(id)).max(0.05)
    }

    /// Load `key=value` lines from a tuning file. Unknown keys and bad values error.
    /// Blank lines and `#` comments are ignored. Later keys override earlier ones.
    pub fn load_file(&mut self, path: &std::path::Path) -> Result<(), String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        self.load_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Parse a tuning document (same format as `--list-tuning` / files on disk).
    pub fn load_str(&mut self, text: &str) -> Result<(), String> {
        for (lineno, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (k, v) = line
                .split_once('=')
                .ok_or_else(|| format!("line {}: expected key=value, got {raw:?}", lineno + 1))?;
            let k = k.trim();
            let v = v.trim();
            self.set(k, v)
                .map_err(|e| format!("line {}: {e}", lineno + 1))?;
        }
        Ok(())
    }

    /// Write every key=value (same order as `--list-tuning`) to a file, with a short header.
    pub fn save_file(&self, path: &std::path::Path) -> Result<(), String> {
        use std::io::Write;
        let mut f = std::fs::File::create(path)
            .map_err(|e| format!("write {}: {e}", path.display()))?;
        writeln!(f, "# holofront tuning — one key=value per line. Lines starting with # are comments.")
            .map_err(|e| e.to_string())?;
        writeln!(f, "# Override on the CLI with --set key=value after --tuning PATH.")
            .map_err(|e| e.to_string())?;
        writeln!(f).map_err(|e| e.to_string())?;
        for (k, v) in self.list() {
            writeln!(f, "{k}={v}").map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Set a field by snake_case name. Returns Err with a message on unknown key / bad value.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        macro_rules! set_f32 {
            ($field:ident) => {
                if key == stringify!($field) {
                    self.$field = value.parse().map_err(|_| format!("expected f32 for {key}"))?;
                    return Ok(());
                }
            };
        }
        macro_rules! set_u32 {
            ($field:ident) => {
                if key == stringify!($field) {
                    self.$field = value.parse().map_err(|_| format!("expected u32 for {key}"))?;
                    return Ok(());
                }
            };
        }
        macro_rules! set_usize {
            ($field:ident) => {
                if key == stringify!($field) {
                    self.$field = value.parse().map_err(|_| format!("expected usize for {key}"))?;
                    return Ok(());
                }
            };
        }

        set_f32!(unit_radius);
        set_f32!(unit_height);
        set_f32!(eye_height);
        set_f32!(chest_height);
        set_f32!(gravity);
        set_f32!(jump_speed);
        set_f32!(headshot_height);
        set_f32!(headshot_mult);
        set_f32!(damage_scale);
        set_u32!(kill_points);
        set_u32!(vehicle_kill_points);
        set_u32!(capture_points);
        set_u32!(force_kill_points);
        set_u32!(force_assist_points);
        set_u32!(force_capture_points);
        set_u32!(assist_points);
        set_f32!(assist_window);
        set_f32!(respawn_delay);
        set_f32!(pickup_ttl);
        set_f32!(pickup_radius);
        set_f32!(health_pack_hp);
        set_f32!(drop_health_chance);
        set_f32!(drop_ammo_chance);
        set_usize!(max_pickups);
        set_usize!(max_mines);
        set_f32!(mine_arm_time);
        set_f32!(mine_trigger);
        set_f32!(mine_damage);
        set_f32!(mine_splash);
        set_f32!(bleed_rate);
        set_f32!(capture_rate);
        set_f32!(domination_secs);
        set_f32!(vehicle_build_time);
        set_f32!(bot_board_chance);
        set_f32!(tank_health);
        set_f32!(tank_speed);
        set_f32!(tank_turn);
        set_f32!(tank_radius);
        set_f32!(tank_hover);
        set_f32!(tank_cannon_damage);
        set_f32!(tank_cannon_cooldown);
        set_f32!(tank_cannon_speed);
        set_f32!(tank_cannon_range);
        set_f32!(tank_cannon_splash);
        set_f32!(vehicle_explosion_damage);
        set_f32!(vehicle_explosion_radius);
        set_f32!(vehicle_rebuild_time);
        set_f32!(dash_time);
        set_f32!(shield_time);
        set_f32!(cloak_time);
        set_f32!(overdrive_time);
        set_f32!(sensor_time);
        set_f32!(sensor_range);
        set_f32!(rally_time);
        set_f32!(rally_range);
        set_f32!(roll_time);
        set_f32!(roll_speed);
        set_f32!(roll_cooldown);
        set_f32!(roll_height);
        set_f32!(grenade_speed);
        set_f32!(grenade_gravity);
        set_f32!(grenade_fuse);
        set_f32!(grenade_damage);
        set_f32!(grenade_radius);
        set_f32!(grenade_loft);
        set_f32!(force_pull_range);
        set_f32!(force_pull_arc);
        set_f32!(force_pull_speed);
        set_f32!(force_pull_damage);
        set_f32!(force_leap_speed);
        set_f32!(force_leap_vz);
        set_f32!(deflect_arc);
        set_f32!(deflect_chance);
        set_f32!(deflect_chance_swing);
        set_f32!(force_kill_heal);
        set_f32!(force_teamkill_hurt);
        set_f32!(sword_arc);
        set_f32!(sword_damage);
        set_f32!(sword_cooldown);
        set_f32!(sword_reach);
        set_u32!(knight_unlock);
        set_f32!(knight_health);
        set_f32!(knight_speed);
        set_f32!(force_pull_cooldown);
        set_f32!(force_leap_cooldown);
        set_f32!(soldier_health);
        set_f32!(heavy_health);
        set_f32!(scout_health);
        set_f32!(engineer_health);
        set_f32!(marshal_health);
        set_f32!(vaulter_health);
        set_f32!(warden_health);
        set_f32!(stalker_health);
        set_f32!(soldier_speed);
        set_f32!(heavy_speed);
        set_f32!(scout_speed);
        set_f32!(engineer_speed);
        set_f32!(marshal_speed);
        set_f32!(vaulter_speed);
        set_f32!(warden_speed);
        set_f32!(stalker_speed);
        set_u32!(marshal_unlock);
        set_u32!(vaulter_unlock);
        set_u32!(warden_unlock);
        set_u32!(stalker_unlock);
        set_f32!(soldier_damage_mult);
        set_f32!(heavy_damage_mult);
        set_f32!(scout_damage_mult);
        set_f32!(engineer_damage_mult);
        set_f32!(marshal_damage_mult);
        set_f32!(vaulter_damage_mult);
        set_f32!(warden_damage_mult);
        set_f32!(stalker_damage_mult);
        set_f32!(knight_damage_mult);
        set_f32!(soldier_rof_mult);
        set_f32!(heavy_rof_mult);
        set_f32!(scout_rof_mult);
        set_f32!(engineer_rof_mult);
        set_f32!(marshal_rof_mult);
        set_f32!(vaulter_rof_mult);
        set_f32!(warden_rof_mult);
        set_f32!(stalker_rof_mult);
        set_f32!(knight_rof_mult);
        set_f32!(grenade_cooldown);
        set_f32!(overdrive_cooldown);
        set_f32!(sensor_cooldown);
        set_f32!(mine_cooldown);
        set_f32!(rally_cooldown);
        set_f32!(dash_cooldown);
        set_f32!(shield_cooldown);
        set_f32!(cloak_cooldown);
        set_f32!(bot_skill_min);
        set_f32!(bot_skill_max);
        set_f32!(bot_react_min);
        set_f32!(bot_react_max);
        set_f32!(post_resupply_rate);
                set_f32!(shield_damage_factor);
        set_f32!(move_accel);
        set_f32!(move_friction);
        set_f32!(air_control);
        set_f32!(dash_speed_mult);
        set_f32!(rally_speed_mult);
        set_f32!(overdrive_rof_mult);
        set_f32!(overdrive_reload_mult);
        set_f32!(dry_fire_cooldown);
        set_f32!(sword_swing_time);
        set_f32!(impulse_decay);
        set_f32!(mouse_sens_base);
        set_f32!(pitch_limit);
        set_f32!(zoom_rate);
        set_f32!(zoom_fov_factor);
        set_f32!(zoom_sens_scale);
        set_f32!(view_bob_rate);
        set_f32!(third_person_dist);
        set_f32!(third_person_shoulder);
        set_f32!(death_orbit_speed);
        set_f32!(roll_eye_height);
        set_u32!(max_sim_steps);
        set_f32!(vehicle_accel);
        set_f32!(vehicle_turn_mult);

        Err(format!("unknown tuning key '{key}' (use --list-tuning)"))
    }

    /// Human-readable dump of every key=value (stable order).
    pub fn list(&self) -> Vec<(&'static str, String)> {
        macro_rules! pair {
            ($field:ident) => {
                (stringify!($field), format!("{}", self.$field))
            };
        }
        vec![
            pair!(unit_radius),
            pair!(unit_height),
            pair!(eye_height),
            pair!(chest_height),
            pair!(gravity),
            pair!(jump_speed),
            pair!(headshot_height),
            pair!(headshot_mult),
            pair!(damage_scale),
            pair!(kill_points),
            pair!(vehicle_kill_points),
            pair!(capture_points),
            pair!(force_kill_points),
            pair!(force_assist_points),
            pair!(force_capture_points),
            pair!(assist_points),
            pair!(assist_window),
            pair!(respawn_delay),
            pair!(pickup_ttl),
            pair!(pickup_radius),
            pair!(health_pack_hp),
            pair!(drop_health_chance),
            pair!(drop_ammo_chance),
            pair!(max_pickups),
            pair!(max_mines),
            pair!(mine_arm_time),
            pair!(mine_trigger),
            pair!(mine_damage),
            pair!(mine_splash),
            pair!(bleed_rate),
            pair!(capture_rate),
            pair!(domination_secs),
            pair!(vehicle_build_time),
            pair!(bot_board_chance),
            pair!(tank_health),
            pair!(tank_speed),
            pair!(tank_turn),
            pair!(tank_radius),
            pair!(tank_hover),
            pair!(tank_cannon_damage),
            pair!(tank_cannon_cooldown),
            pair!(tank_cannon_speed),
            pair!(tank_cannon_range),
            pair!(tank_cannon_splash),
            pair!(vehicle_explosion_damage),
            pair!(vehicle_explosion_radius),
            pair!(vehicle_rebuild_time),
            pair!(dash_time),
            pair!(shield_time),
            pair!(cloak_time),
            pair!(overdrive_time),
            pair!(sensor_time),
            pair!(sensor_range),
            pair!(rally_time),
            pair!(rally_range),
            pair!(roll_time),
            pair!(roll_speed),
            pair!(roll_cooldown),
            pair!(roll_height),
            pair!(grenade_speed),
            pair!(grenade_gravity),
            pair!(grenade_fuse),
            pair!(grenade_damage),
            pair!(grenade_radius),
            pair!(grenade_loft),
            pair!(force_pull_range),
            pair!(force_pull_arc),
            pair!(force_pull_speed),
            pair!(force_pull_damage),
            pair!(force_leap_speed),
            pair!(force_leap_vz),
            pair!(deflect_arc),
            pair!(deflect_chance),
            pair!(deflect_chance_swing),
            pair!(force_kill_heal),
            pair!(force_teamkill_hurt),
            pair!(sword_arc),
            pair!(sword_damage),
            pair!(sword_cooldown),
            pair!(sword_reach),
            pair!(knight_unlock),
            pair!(knight_health),
            pair!(knight_speed),
            pair!(force_pull_cooldown),
            pair!(force_leap_cooldown),
            pair!(soldier_health),
            pair!(heavy_health),
            pair!(scout_health),
            pair!(engineer_health),
            pair!(marshal_health),
            pair!(vaulter_health),
            pair!(warden_health),
            pair!(stalker_health),
            pair!(soldier_speed),
            pair!(heavy_speed),
            pair!(scout_speed),
            pair!(engineer_speed),
            pair!(marshal_speed),
            pair!(vaulter_speed),
            pair!(warden_speed),
            pair!(stalker_speed),
            pair!(marshal_unlock),
            pair!(vaulter_unlock),
            pair!(warden_unlock),
            pair!(stalker_unlock),
            pair!(soldier_damage_mult),
            pair!(heavy_damage_mult),
            pair!(scout_damage_mult),
            pair!(engineer_damage_mult),
            pair!(marshal_damage_mult),
            pair!(vaulter_damage_mult),
            pair!(warden_damage_mult),
            pair!(stalker_damage_mult),
            pair!(knight_damage_mult),
            pair!(soldier_rof_mult),
            pair!(heavy_rof_mult),
            pair!(scout_rof_mult),
            pair!(engineer_rof_mult),
            pair!(marshal_rof_mult),
            pair!(vaulter_rof_mult),
            pair!(warden_rof_mult),
            pair!(stalker_rof_mult),
            pair!(knight_rof_mult),
            pair!(grenade_cooldown),
            pair!(overdrive_cooldown),
            pair!(sensor_cooldown),
            pair!(mine_cooldown),
            pair!(rally_cooldown),
            pair!(dash_cooldown),
            pair!(shield_cooldown),
            pair!(cloak_cooldown),
            pair!(bot_skill_min),
            pair!(bot_skill_max),
            pair!(bot_react_min),
            pair!(bot_react_max),
            pair!(post_resupply_rate),
            pair!(shield_damage_factor),
            pair!(move_accel),
            pair!(move_friction),
            pair!(air_control),
            pair!(dash_speed_mult),
            pair!(rally_speed_mult),
            pair!(overdrive_rof_mult),
            pair!(overdrive_reload_mult),
            pair!(dry_fire_cooldown),
            pair!(sword_swing_time),
            pair!(impulse_decay),
            pair!(mouse_sens_base),
            pair!(pitch_limit),
            pair!(zoom_rate),
            pair!(zoom_fov_factor),
            pair!(zoom_sens_scale),
            pair!(view_bob_rate),
            pair!(third_person_dist),
            pair!(third_person_shoulder),
            pair!(death_orbit_speed),
            pair!(roll_eye_height),
            pair!(max_sim_steps),
            pair!(vehicle_accel),
            pair!(vehicle_turn_mult),
        ]
    }
}
