//! Command-line options shared by the `sim`, `shot` and `play` programs.

use std::path::PathBuf;

use crate::game::{Config, MapId};
use crate::tuning::Tuning;

/// Flags every program understands:
/// `--seed N --map dune|basin --players N --bots N --tickets N --minutes M
///  --no-vehicles --no-friendly-fire --no-drops
///  --tuning FILE --write-tuning FILE --set key=value --list-tuning`
pub struct Common {
    pub seed: u64,
    pub map: MapId,
    /// Total players (both teams), 2..=256.
    pub players: Option<usize>,
    /// Units per team (overrides `players`).
    pub bots_per_team: Option<usize>,
    pub tickets: Option<i32>,
    pub minutes: Option<f32>,
    pub vehicles: bool,
    pub friendly_fire: bool,
    pub drops: bool,
    pub tuning: Tuning,
    pub list_tuning: bool,
    /// If set, write the effective tuning to this path after parsing (before run).
    pub write_tuning: Option<PathBuf>,
}

pub const COMMON_HELP: &str = "[--seed N] [--map basin|dune] [--players N (2-256)] [--bots PER_TEAM] [--tickets N] [--minutes M] [--no-vehicles] [--no-friendly-fire] [--no-drops] [--tuning FILE] [--write-tuning FILE] [--set key=value]... [--list-tuning]";

/// Default on-disk name: loaded automatically when present in the working directory.
pub const DEFAULT_TUNING_FILE: &str = "tuning.txt";

impl Default for Common {
    fn default() -> Self {
        let mut tuning = Tuning::default();
        // Auto-load ./tuning.txt when present so a checked-in file controls the game.
        let auto = std::path::Path::new(DEFAULT_TUNING_FILE);
        if auto.is_file() {
            if let Err(e) = tuning.load_file(auto) {
                eprintln!("warning: could not load {DEFAULT_TUNING_FILE}: {e}");
            }
        }
        Common {
            seed: 1,
            map: MapId::Basin,
            players: None,
            bots_per_team: None,
            tickets: None,
            minutes: None,
            vehicles: true,
            friendly_fire: true,
            drops: true,
            tuning,
            list_tuning: false,
            write_tuning: None,
        }
    }
}

impl Common {
    /// Consume `arg` (and its value from `it`) if it is a shared flag. Returns whether it was.
    pub fn take(&mut self, arg: &str, it: &mut impl Iterator<Item = String>) -> bool {
        let mut val = |name: &str| it.next().unwrap_or_else(|| panic!("{name} needs a value"));
        match arg {
            "--seed" => self.seed = val("--seed").parse().expect("--seed N"),
            "--map" => {
                self.map = match val("--map").as_str() {
                    "basin" | "grand_basin" => MapId::Basin,
                    "dune" | "dune_crossing" => MapId::Dune,
                    other => panic!("unknown map {other:?} (basin or dune)"),
                }
            }
            "--players" => self.players = Some(val("--players").parse::<usize>().expect("--players N").clamp(2, 256)),
            "--bots" => self.bots_per_team = Some(val("--bots").parse::<usize>().expect("--bots N").clamp(1, 128)),
            "--tickets" => self.tickets = Some(val("--tickets").parse().expect("--tickets N")),
            "--minutes" => self.minutes = Some(val("--minutes").parse().expect("--minutes M")),
            "--no-vehicles" => self.vehicles = false,
            "--no-friendly-fire" => self.friendly_fire = false,
            "--no-drops" => self.drops = false,
            "--list-tuning" => self.list_tuning = true,
            "--tuning" => {
                let path = PathBuf::from(val("--tuning"));
                self.tuning
                    .load_file(&path)
                    .unwrap_or_else(|e| panic!("{e}"));
            }
            "--write-tuning" => self.write_tuning = Some(PathBuf::from(val("--write-tuning"))),
            "--set" => {
                let pair = val("--set");
                let (k, v) = pair.split_once('=').unwrap_or_else(|| panic!("--set needs key=value, got {pair}"));
                self.tuning.set(k.trim(), v.trim()).unwrap_or_else(|e| panic!("{e}"));
            }
            _ => return false,
        }
        true
    }

    /// Build the match configuration. `default_players` applies when none is given.
    pub fn config(&self, default_players: usize) -> Config {
        let mut cfg = match self.map {
            MapId::Basin => Config::basin(self.players.unwrap_or(default_players)),
            MapId::Dune => {
                let mut c = Config::default();
                if let Some(p) = self.players {
                    c.bots_per_team = (p / 2).max(1);
                }
                c
            }
        };
        if let Some(b) = self.bots_per_team {
            cfg.bots_per_team = b;
        }
        if let Some(t) = self.tickets {
            cfg.tickets = t;
        }
        if let Some(m) = self.minutes {
            cfg.time_limit = m * 60.0;
        }
        cfg.seed = self.seed;
        cfg.vehicles = self.vehicles;
        cfg.friendly_fire = self.friendly_fire;
        cfg.drops = self.drops;
        cfg.tuning = self.tuning.clone();
        // Keep Config.domination_secs in sync with the tunable.
        cfg.domination_secs = self.tuning.domination_secs;
        cfg
    }

    /// Apply `--write-tuning` / `--list-tuning` side effects. Call after parsing args.
    pub fn maybe_list_and_exit(&self) {
        if let Some(path) = &self.write_tuning {
            self.tuning
                .save_file(path)
                .unwrap_or_else(|e| panic!("{e}"));
            eprintln!("wrote tuning to {}", path.display());
        }
        if self.list_tuning {
            for (k, v) in self.tuning.list() {
                println!("{k}={v}");
            }
            std::process::exit(0);
        }
        // --write-tuning alone still continues into the program unless combined with --list-tuning
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Common {
        // Fresh defaults without auto-loading ./tuning.txt
        let mut c = Common {
            seed: 1,
            map: MapId::Basin,
            players: None,
            bots_per_team: None,
            tickets: None,
            minutes: None,
            vehicles: true,
            friendly_fire: true,
            drops: true,
            tuning: Tuning::default(),
            list_tuning: false,
            write_tuning: None,
        };
        let mut it = args.iter().map(|s| s.to_string());
        while let Some(a) = it.next() {
            assert!(c.take(&a, &mut it), "{a} not recognised");
        }
        c
    }

    #[test]
    fn players_flag_scales_the_big_map_match() {
        let cfg = parse(&["--players", "256"]).config(64);
        assert_eq!((cfg.bots_per_team, cfg.map), (128, MapId::Basin));
        assert!((2000..3500).contains(&cfg.tickets), "tickets scale with players: {}", cfg.tickets);
        assert_eq!(cfg.max_pads, 18);
        let small = parse(&[]).config(64);
        assert_eq!(small.bots_per_team, 32);
        assert!(small.max_pads < cfg.max_pads);
    }

    #[test]
    fn player_count_is_capped_at_256() {
        assert_eq!(parse(&["--players", "9999"]).config(64).bots_per_team, 128);
    }

    #[test]
    fn flags_override_and_dune_still_works() {
        let c = parse(&["--map", "dune", "--players", "20", "--no-friendly-fire", "--no-vehicles", "--seed", "9", "--minutes", "5"]).config(64);
        assert_eq!((c.map, c.bots_per_team, c.friendly_fire, c.vehicles, c.seed), (MapId::Dune, 10, false, false, 9));
        assert_eq!(c.time_limit, 300.0);
    }

    #[test]
    fn set_overrides_tuning() {
        let c = parse(&["--set", "knight_health=999", "--set", "damage_scale=0.25"]);
        assert!((c.tuning.knight_health - 999.0).abs() < 0.01);
        assert!((c.tuning.damage_scale - 0.25).abs() < 0.001);
        let cfg = c.config(64);
        assert!((cfg.tuning.knight_health - 999.0).abs() < 0.01);
    }

    #[test]
    fn load_str_and_file_round_trip() {
        let mut t = Tuning::default();
        t.load_str("knight_health=321\ndamage_scale=0.3\n# comment\nmove_accel=99\n")
            .unwrap();
        assert!((t.knight_health - 321.0).abs() < 0.01);
        assert!((t.damage_scale - 0.3).abs() < 0.001);
        assert!((t.move_accel - 99.0).abs() < 0.01);

        let dir = std::env::temp_dir().join("holofront_tuning_test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("t.txt");
        t.save_file(&path).unwrap();
        let mut t2 = Tuning::default();
        t2.load_file(&path).unwrap();
        assert!((t2.knight_health - 321.0).abs() < 0.01);
        assert!((t2.move_accel - 99.0).abs() < 0.01);
    }

    #[test]
    fn tuning_flag_loads_file() {
        let dir = std::env::temp_dir().join("holofront_tuning_test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("cli.txt");
        std::fs::write(&path, "soldier_health=88\n").unwrap();
        let c = parse(&["--tuning", path.to_str().unwrap(), "--set", "soldier_health=90"]);
        // --set after --tuning wins
        assert!((c.tuning.soldier_health - 90.0).abs() < 0.01);
    }
}
