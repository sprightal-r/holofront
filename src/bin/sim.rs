//! Headless bot-vs-bot match runner with a statistics report.
//!
//!   cargo run --release --bin sim -- --seed 7 --bots 12 --png-dir out --png-every 60

use std::collections::BTreeMap;
use std::path::PathBuf;

use holofront::classes::{def, rank_name, TEAM_NAMES};
use holofront::cli::{Common, COMMON_HELP};
use holofront::components::*;
use holofront::game::{EndReason, Event};
use holofront::map::POST_RADIUS;
use holofront::math::Vec2;
use holofront::render::{self, Framebuffer, View};
use holofront::{png, Config, Game};

struct Args {
    cfg: Config,
    events: bool,
    png_dir: Option<PathBuf>,
    png_every: f32,
}

fn parse_args() -> Args {
    let mut common = Common::default();
    let mut events = false;
    let mut png_dir = None;
    let mut png_every = 60.0;
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--events" => events = true,
            "--png-dir" => png_dir = Some(PathBuf::from(it.next().expect("--png-dir needs a value"))),
            "--png-every" => png_every = it.next().expect("--png-every needs a value").parse().expect("png-every"),
            "-h" | "--help" => {
                println!("sim {COMMON_HELP} [--events] [--png-dir DIR] [--png-every SECS]");
                std::process::exit(0);
            }
            other => {
                if !common.take(other, &mut it) {
                    panic!("unknown argument {other} (try --help)");
                }
            }
        }
    }
    common.maybe_list_and_exit();
    Args { cfg: common.config(64), events, png_dir, png_every }
}

fn main() {
    let args = parse_args();
    let mut g = Game::new(args.cfg.clone());
    if let Some(d) = &args.png_dir {
        std::fs::create_dir_all(d).expect("create png dir");
    }

    let mut kills_by_weapon: BTreeMap<&'static str, u32> = BTreeMap::new();
    let mut deaths_by_class: BTreeMap<&'static str, u32> = BTreeMap::new();
    let mut kills_by_class: BTreeMap<&'static str, u32> = BTreeMap::new();
    let mut captures = 0u32;
    let mut vehicles_destroyed = 0u32;
    let mut teamkills = 0u32;
    let mut tk_by_weapon: BTreeMap<&'static str, u32> = BTreeMap::new();
    let mut stuck_samples = 0u64;
    let mut bot_samples = 0u64;
    let mut history: BTreeMap<u32, Vec<Vec2>> = BTreeMap::new(); // last 5 s of positions per bot
    let mut next_png = 0.0f32;
    let mut png_idx = 0;
    let wall = std::time::Instant::now();

    while g.outcome.is_none() {
        g.step();
        for ev in g.take_events() {
            match ev {
                Event::Kill { killer, victim, weapon, friendly } => {
                    teamkills += friendly as u32;
                    if friendly {
                        *tk_by_weapon.entry(weapon).or_default() += 1;
                    }
                    *kills_by_weapon.entry(weapon).or_default() += 1;
                    if let Some(Ok(c)) = killer.map(|k| g.world.get::<&Class>(k)) {
                        *kills_by_class.entry(def(c.0).name).or_default() += 1;
                    }
                    if let Ok(c) = g.world.get::<&Class>(victim) {
                        *deaths_by_class.entry(def(c.0).name).or_default() += 1;
                    }
                }
                Event::PostCaptured { post, team } => {
                    captures += 1;
                    if args.events {
                        println!("[{:6.1}s] {} captured {}", g.time, TEAM_NAMES[team as usize], g.map.posts[post].name);
                    }
                }
                Event::PostNeutralized { post, previous } => {
                    if args.events {
                        println!("[{:6.1}s] {} lost {}", g.time, TEAM_NAMES[previous as usize], g.map.posts[post].name);
                    }
                }
                Event::MatchEnded(o) => println!("[{:6.1}s] match ended: {o:?}", g.time),
                Event::VehicleDestroyed { .. } => vehicles_destroyed += 1,
                Event::Damage { .. } | Event::Explosion { .. } | Event::Sfx { .. } | Event::PickedUp { .. } | Event::ForceReady { .. } | Event::ClassChanged { .. } => {}
            }
        }

        // Once a second: flag bots that moved <1 tile in 5 s while outside every post zone.
        if g.tick % 60 == 0 {
            for (e, (pos, life, _)) in g.world.query::<(&Position, &Life, &Brain)>().iter() {
                let h = history.entry(e.id()).or_default();
                if !matches!(life, Life::Alive) {
                    h.clear();
                    continue;
                }
                h.push(pos.0);
                if h.len() > 5 {
                    h.remove(0);
                    bot_samples += 1;
                    let in_zone = g.map.posts.iter().any(|p| pos.0.dist(p.pos) < POST_RADIUS);
                    if !in_zone && h[0].dist(pos.0) < 1.0 {
                        stuck_samples += 1;
                    }
                }
            }
        }

        if let Some(dir) = &args.png_dir {
            if g.time >= next_png || g.outcome.is_some() {
                next_png += args.png_every;
                let mut fb = Framebuffer::new(1040, 700);
                let view = View::fit(&g.map, fb.w, fb.h);
                render::draw_world(&mut fb, &g, &view);
                render::draw_hud(&mut fb, &g, &[], None);
                png::write_png(&dir.join(format!("frame_{png_idx:03}.png")), fb.w, fb.h, &fb.px).expect("write png");
                png_idx += 1;
            }
        }
    }

    // ---------------------------------------------------------------- report
    let o = g.outcome.unwrap();
    let mins = g.time / 60.0;
    let n = args.cfg.bots_per_team;
    println!("\n=== {} | seed {} | {n}v{n} ===", g.map.name, args.cfg.seed);
    let winner = o.winner.map_or("draw".to_string(), |w| TEAM_NAMES[w as usize].to_string());
    let reason = match o.reason {
        EndReason::TicketsDepleted => "reinforcements depleted",
        EndReason::Domination => "held every command post",
        EndReason::TimeLimit => "time limit",
    };
    println!("winner: {winner} ({reason}) after {mins:.1} min  [{} ticks in {:.2}s wall time]", g.tick, wall.elapsed().as_secs_f32());
    println!("tickets left: {} {} / {} {}", TEAM_NAMES[0], g.tickets[0].max(0), TEAM_NAMES[1], g.tickets[1].max(0));
    println!("post captures: {captures} ({:.1}/min)", captures as f32 / mins);
    let deaths: u32 = deaths_by_class.values().sum();
    let avg_life = (g.time * 2.0 * n as f32) / deaths.max(1) as f32;
    println!("deaths: {deaths} ({:.1}/min), roughly {avg_life:.0}s per unit per life incl. respawn wait", deaths as f32 / mins);
    println!("vehicles destroyed: {vehicles_destroyed}   teamkills: {teamkills}");
    println!("bots flagged stuck: {:.1}% of samples", 100.0 * stuck_samples as f32 / bot_samples.max(1) as f32);

    println!("teamkills by weapon: {tk_by_weapon:?}");
    println!("\nkills by weapon:");
    for (w, k) in &kills_by_weapon {
        println!("  {w:<16}{k:>5}");
    }
    println!("class      kills deaths   K/D");
    for (c, d) in &deaths_by_class {
        let k = kills_by_class.get(c).copied().unwrap_or(0);
        println!("  {c:<10}{k:>5}{d:>7}{:>7.2}", k as f32 / (*d).max(1) as f32);
    }

    let mut rows: Vec<(String, u8, Score, &'static str)> =
        g.world.query::<(&Callsign, &Team, &Score, &Class)>().iter().map(|(_, (n, t, s, c))| (n.0.clone(), t.0, *s, def(c.0).name)).collect();
    rows.sort_by(|a, b| b.2.points.cmp(&a.2.points));
    println!("\ntop scorers:");
    println!("  {:<8}{:<10}{:<10}{:>5}{:>7}{:>8}{:>6}  rank", "unit", "team", "class", "pts", "kills", "deaths", "caps");
    for (n, t, s, c) in rows.iter().take(6) {
        println!("  {n:<8}{:<10}{c:<10}{:>5}{:>7}{:>8}{:>6}  {}", TEAM_NAMES[*t as usize], s.points, s.kills, s.deaths, s.captures, rank_name(s.points));
    }
}
