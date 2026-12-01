//! Playable 3D frontend (software rendered - no GPU needed).
//!
//!   cargo run --release --features viewer --bin play
//!   cargo run --release --features full --bin play   # viewer + realtime audio
//!
//! Controls
//!   W A S D       move (drive when in a tank)      Mouse        look / aim (captured)
//!   Left click    fire                             Right click  class ability
//!   F             roll / dodge                     R            reload (or new match when over)
//!   G             second ability (Force Leap)      Middle click block (Knight) / zoom (others)
//!   Enter / E     board vehicle OR switch class at owned base (1-7 queues class)
//!   Space         jump                             E            enter / leave hover tank
//!   V             first / third person             1-7          pick class for next spawn
//!   Z / X         cycle spawn post while down      Esc          release mouse / pause; Esc again = quit
//!
//! Options (shared + viewer):
//!   --seed N  --map basin|dune  --players N  --bots N  --tickets N  --minutes M
//!   --no-vehicles --no-friendly-fire --no-drops
//!   --spectate  --res WxH  --scale N  --fov DEG  --sens X  --warmup SECS
//!   --selftest FRAMES [--screenshot out.png] [--board-tank]

use std::collections::HashSet;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use hecs::Entity;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, ElementState, Event, MouseButton, WindowEvent};
use winit::event_loop::{ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowBuilder};

use holofront::classes::{def, roster, HOVER_TANK, TEAM_NAMES};
use holofront::cli::{Common, COMMON_HELP};
use holofront::components::*;
use holofront::game::{Event as GameEvent, Sfx, DT, EYE_HEIGHT};
use holofront::gfx::{Camera, Canvas};
use holofront::hud3d::{self, HudState};
use holofront::math::{Vec2, Vec3};
use holofront::render::TEAM_COLOR;
use holofront::scene::{self, Effect, EffectKind, GunView, SceneCache, ViewOpts};
#[cfg(feature = "audio")]
use holofront::audio::{self, backend::AudioOut, Director, Listener};

use holofront::{png, Config, Game};

struct Opts {
    cfg: Config,
    spectate: bool,
    res: (usize, usize),
    scale: usize,
    fov: f32,
    sens: f32,
    warmup: f32,
    selftest: Option<u32>,
    screenshot: Option<PathBuf>,
    board_tank: bool,
}

fn parse() -> Opts {
    let mut common = Common::default();
    let mut o = Opts {
        cfg: Config::default(),
        spectate: false,
        res: (1280, 720),
        scale: 1,
        fov: 78.0,
        sens: 1.0,
        warmup: 0.0,
        selftest: None,
        screenshot: None,
        board_tank: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut v = |n: &str| it.next().unwrap_or_else(|| panic!("{n} needs a value"));
        match a.as_str() {
            "--spectate" => o.spectate = true,
            "--res" => {
                let s = v("--res");
                let (w, h) = s.split_once('x').expect("--res WxH");
                o.res = (w.parse().expect("width"), h.parse().expect("height"));
            }
            "--scale" => o.scale = v("--scale").parse::<usize>().expect("scale").max(1),
            "--fov" => o.fov = v("--fov").parse().expect("fov"),
            "--sens" => o.sens = v("--sens").parse().expect("sens"),
            "--warmup" => o.warmup = v("--warmup").parse().expect("warmup"),
            "--selftest" => o.selftest = Some(v("--selftest").parse().expect("frames")),
            "--screenshot" => o.screenshot = Some(PathBuf::from(v("--screenshot"))),
            "--board-tank" => o.board_tank = true,
            "-h" | "--help" => {
                println!(
                    "play {COMMON_HELP} [--spectate] [--res WxH] [--scale N] [--fov DEG] [--sens X] [--warmup SECS] [--selftest FRAMES] [--screenshot FILE.png] [--board-tank]"
                );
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
    o.cfg = common.config(64);
    o.cfg.with_player = !o.spectate;
    o
}

fn look_angles(from: Vec3, to: Vec3) -> (f32, f32) {
    let d = to - from;
    (d.y.atan2(d.x), d.z.atan2((d.x * d.x + d.y * d.y).sqrt()))
}

#[derive(Default)]
struct Keys {
    down: HashSet<KeyCode>,
    pressed: HashSet<KeyCode>,
}

impl Keys {
    fn held(&self, k: KeyCode) -> bool {
        self.down.contains(&k)
    }
    fn hit(&self, k: KeyCode) -> bool {
        self.pressed.contains(&k)
    }
}

/// Rising-edge inputs that must survive until at least one sim step consumes them.
#[derive(Default, Clone, Copy)]
struct Pending {
    roll: bool,
    reload: bool,
    ability: bool,
    ability2: bool,
    interact: bool,
    force_accept: bool,
}

struct App {
    opts: Opts,
    game: Game,
    cache: SceneCache,
    canvas: Canvas,
    hud: HudState,
    effects: Vec<Effect>,
    keys: Keys,
    pending: Pending,
    lmb: bool,
    rmb: bool,
    mmb_edge: bool,
    mmb: bool,
    mouse: (f32, f32),
    yaw: f32,
    pitch: f32,
    third: bool,
    zoomed: bool,
    zoom: f32,
    grabbed: bool,
    paused: bool,
    acc: f32,
    frame: u32,
    bob: f32,
    /// Player earned enough force points — prompt to become Knight.
    force_offer: bool,
    spawn_pref: Option<usize>,
    free_cam: Vec3,
    cam: Camera,
    #[cfg(feature = "audio")]
    audio: Option<AudioOut>,
    #[cfg(feature = "audio")]
    director: Director,
}

impl App {
    fn new(opts: Opts) -> App {
        let mut game = Game::new(opts.cfg.clone());
        for _ in 0..(opts.warmup * 60.0) as u32 {
            game.step();
        }
        game.take_events();
        let cache = SceneCache::new(&game.map, &game.pads);
        let (rw, rh) = (opts.res.0 / opts.scale, opts.res.1 / opts.scale);
        let (yaw, pitch) = game
            .player
            .and_then(|p| game.world.get::<&Facing>(p).ok().map(|f| (f.0, 0.0)))
            .unwrap_or((0.0, 0.0));
        let (mw, mh) = (game.map.w as f32, game.map.h as f32);
        let free_cam = Vec3::new(mw * 0.5, mh * 0.55, (mw.max(mh) * 0.22).max(28.0));
        let mut hud = HudState::default();
        hud.help = 12.0;
        let cam = Camera::new(free_cam, 0.0, 0.0, opts.fov, rw, rh);
        let mut app = App {
            canvas: Canvas::new(rw, rh),
            cache,
            game,
            hud,
            effects: Vec::new(),
            keys: Keys::default(),
            pending: Pending::default(),
            lmb: false,
            rmb: false,
            mmb_edge: false,
            mmb: false,
            mouse: (0.0, 0.0),
            yaw,
            pitch,
            third: false,
            zoomed: false,
            zoom: 0.0,
            grabbed: false,
            paused: false,
            acc: 0.0,
            frame: 0,
            bob: 0.0,
            force_offer: false,
            spawn_pref: None,
            free_cam,
            cam,
            opts,
            #[cfg(feature = "audio")]
            audio: match AudioOut::start() {
                Ok(a) => {
                    eprintln!("audio: output @ {} Hz", a.device_rate);
                    Some(a)
                }
                Err(e) => {
                    eprintln!("audio: disabled ({e})");
                    None
                }
            },
            #[cfg(feature = "audio")]
            director: Director::new(1),
        };
        if app.opts.spectate {
            let (y, p) = look_angles(app.free_cam, Vec3::new(mw * 0.5, mh * 0.4, 0.0));
            app.yaw = y;
            app.pitch = p;
        }
        app
    }

    fn resize_canvas(&mut self, w: usize, h: usize) {
        let (rw, rh) = ((w / self.opts.scale).max(64), (h / self.opts.scale).max(36));
        if rw != self.canvas.w() || rh != self.canvas.h() {
            self.canvas = Canvas::new(rw, rh);
        }
    }

    fn player_life(&self) -> Option<Life> {
        self.game.player.and_then(|p| self.game.world.get::<&Life>(p).ok().map(|l| *l))
    }

    fn update(&mut self, dt: f32) {
        let scripted = self.opts.selftest.is_some();

        // ---- one-shot UI keys
        if self.keys.hit(KeyCode::KeyV) {
            self.third = !self.third;
        }
        // Knight: middle-mouse is hold-to-block (no zoom). Everyone else: edge toggles zoom.
        let is_knight = self.game.player.and_then(|pe| {
            self.game.world.get::<&Class>(pe).ok().map(|c| c.0 == holofront::classes::ClassId::Knight)
        }).unwrap_or(false);
        if !is_knight && (self.keys.hit(KeyCode::KeyM) || self.mmb_edge) {
            self.zoomed = !self.zoomed;
        }
        if is_knight {
            self.zoomed = false; // Force users don't zoom
        }
        self.mmb_edge = false;

        // R = new match only when the match is over; otherwise it's reload (via pending)
        if self.game.outcome.is_some() && self.keys.hit(KeyCode::KeyR) {
            let mut cfg = self.opts.cfg.clone();
            cfg.seed = cfg.seed.wrapping_add(self.game.tick as u64);
            self.game = Game::new(cfg);
            self.hud = HudState::default();
            self.effects.clear();
            self.spawn_pref = None;
            self.pending = Pending::default();
            self.force_offer = false;
            self.zoomed = false;
            self.zoom = 0.0;
        }

        let player = self.game.player;
        if let Some(pe) = player {
            let team = self.game.team_of(pe).unwrap_or(0);
            // 1-7 class selection (roster is always length 7; index 6 is Knight)
            let class_keys = [
                KeyCode::Digit1,
                KeyCode::Digit2,
                KeyCode::Digit3,
                KeyCode::Digit4,
                KeyCode::Digit5,
                KeyCode::Digit6,
                KeyCode::Digit7,
            ];
            let roster = roster(team);
            for (i, k) in class_keys.iter().enumerate() {
                if i < roster.len() && self.keys.hit(*k) {
                    if self.game.set_player_class(roster[i]) {
                        let name = def(roster[i]).name.to_uppercase();
                        self.hud.push_feed(
                            format!("{name} QUEUED - ENTER AT BASE TO SWITCH"),
                            0x9AD1FF,
                        );
                    } else {
                        self.hud.push_feed("CLASS LOCKED - EARN MORE POINTS".into(), 0xFFE066);
                    }
                }
            }
            // Accept Force unlock prompt with Y or Enter.
            if self.force_offer
                && (self.pending.force_accept
                    || self.keys.hit(KeyCode::KeyY)
                    || self.keys.hit(KeyCode::Enter)
                    || self.keys.hit(KeyCode::NumpadEnter))
            {
                if self.game.accept_force_class(pe) {
                    self.force_offer = false;
                    self.pending.force_accept = false;
                    self.hud.push_feed("FORCE USER — RESPAWNING".into(), 0xC4A0FF);
                }
            }
            let owned: Vec<usize> = (0..self.game.posts.len())
                .filter(|&i| self.game.posts[i].owner == Some(team))
                .collect();
            for (key, step) in [(KeyCode::KeyX, 1isize), (KeyCode::KeyZ, -1)] {
                if self.keys.hit(key) && !owned.is_empty() {
                    let cur = self
                        .spawn_pref
                        .and_then(|p| owned.iter().position(|&o| o == p))
                        .unwrap_or(0) as isize;
                    self.spawn_pref = Some(owned[(cur + step).rem_euclid(owned.len() as isize) as usize]);
                }
            }
        }
        self.hud.spawn_post = self.spawn_pref;

        // ---- latch rising edges so they survive until a step runs
        if self.keys.hit(KeyCode::KeyF) {
            self.pending.roll = true;
        }
        // R is reload while the match is live
        if self.keys.hit(KeyCode::KeyR) && self.game.outcome.is_none() {
            self.pending.reload = true;
        }
        if self.rmb {
            self.pending.ability = true;
        }
        if self.keys.hit(KeyCode::KeyG) {
            self.pending.ability2 = true;
        }
        if self.keys.hit(KeyCode::KeyE) || (self.keys.hit(KeyCode::Enter) && !self.force_offer) {
            self.pending.interact = true;
        }

        // smooth zoom (rate from tuning)
        let zoom_target = if self.zoomed { 1.0 } else { 0.0 };
        let zr = self.game.config.tuning.zoom_rate;
        self.zoom += (zoom_target - self.zoom) * (1.0 - (-zr * dt).exp());
        self.hud.zoom = self.zoom;

        // ---- gather continuous input
        let life = self.player_life();
        let alive = matches!(life, Some(Life::Alive));
        let seated = matches!(life, Some(Life::Seated { .. }));
        let (fx, fy) = (self.yaw.cos(), self.yaw.sin());
        let (rx, ry) = (-self.yaw.sin(), self.yaw.cos());
        let (w, s, a, d) = if scripted {
            (self.frame < 100 || self.frame % 120 < 90, false, false, false)
        } else {
            (
                self.keys.held(KeyCode::KeyW),
                self.keys.held(KeyCode::KeyS),
                self.keys.held(KeyCode::KeyA),
                self.keys.held(KeyCode::KeyD),
            )
        };
        let fwd = (w as i32 - s as i32) as f32;
        let strafe = (d as i32 - a as i32) as f32;

        let mut input = Input {
            spawn_post: self.spawn_pref,
            ..Default::default()
        };
        if scripted {
            self.yaw += 0.012;
            self.pitch = (self.frame as f32 * 0.05).sin() * 0.1;
        }
        input.aim = self.yaw;
        input.pitch = self.pitch;
        let capture = self.grabbed || scripted;
        input.fire = capture && !self.paused && (self.lmb || (scripted && self.frame % 90 < 40));
        // ability / ability2 / roll / reload / interact from pending (rising edges)
        input.ability = capture && !self.paused && (self.pending.ability || (scripted && self.frame % 200 == 150));
        input.ability2 = capture && !self.paused && self.pending.ability2;
        input.roll = capture && !self.paused && self.pending.roll;
        input.reload = capture && !self.paused && self.pending.reload;
        input.block = capture && !self.paused && is_knight && self.mmb;
        input.jump = self.keys.held(KeyCode::Space) || (scripted && self.frame % 140 == 70);
        input.interact = self.pending.interact;
        if seated {
            input.throttle = fwd;
            input.steer = strafe;
        } else {
            input.move_dir = Vec2::new(fx, fy) * fwd + Vec2::new(rx, ry) * strafe;
        }

        // third person: converge aim on whatever is under the crosshair
        if self.third && alive && !scripted {
            if let Some(eye) = player.and_then(|p| self.game.eye_of(p)) {
                let dir = self.cam.fwd;
                let t = self
                    .game
                    .map
                    .ray_hit(self.cam.pos, self.cam.pos + dir * 120.0)
                    .map_or(120.0, |t| t * 120.0);
                let target = self.cam.pos + dir * t;
                if target.dist(eye) > 3.0 {
                    let (y, p) = look_angles(eye, target);
                    input.aim = y;
                    input.pitch = p;
                }
            }
        }

        let mut steps = 0;
        if !self.paused {
            self.game.set_player_input(input);
            if alive && (fwd != 0.0 || strafe != 0.0) {
                self.bob += dt * 9.0;
            }
            self.acc += dt;
            while self.acc >= DT && steps < 6 {
                self.game.step();
                self.acc -= DT;
                steps += 1;
            }
            if steps == 6 {
                self.acc = 0.0;
            }
        }
        // clear pending edges only after at least one step actually ran
        if steps >= 1 {
            self.pending = Pending::default();
        }

        self.handle_events(dt);
    }

    fn handle_events(&mut self, dt: f32) {
        let me = self.game.player;
        let events = self.game.take_events();

        #[cfg(feature = "audio")]
        {
            let listener = Listener {
                pos: self.cam.pos,
                yaw: self.cam.yaw,
            };
            self.director.begin_frame();
            for ev in &events {
                self.director.handle_event(&self.game, ev, &listener, me);
            }
            self.director.update(&self.game, &listener, me, dt);
            let cmds = self.director.take();
            if let Some(out) = &self.audio {
                out.send(cmds);
            }
        }

        for ev in events {
            match ev {
                GameEvent::Kill {
                    killer: Some(k),
                    victim,
                    friendly,
                    ..
                } => {
                    let col = if friendly {
                        0xFF6060
                    } else {
                        TEAM_COLOR[self.game.team_of(k).unwrap_or(0) as usize]
                    };
                    let verb = if friendly { "TEAMKILLED" } else { "KILLED" };
                    self.hud.push_feed(
                        format!("{} {} {}", self.game.callsign(k), verb, self.game.callsign(victim)),
                        col,
                    );
                    if Some(victim) == me {
                        self.hud.killer = Some(self.game.callsign(k));
                    }
                }
                GameEvent::Kill { victim, .. } => {
                    self.hud.push_feed(format!("{} DIED", self.game.callsign(victim)), 0x9AA3AF);
                    if Some(victim) == me {
                        self.hud.killer = None;
                    }
                }
                GameEvent::Damage {
                    source,
                    target,
                    headshot,
                    ..
                } => {
                    if source.is_some() && source == me {
                        self.hud.hit_marker = 0.25;
                        self.hud.hit_head = headshot;
                    }
                    if Some(target) == me {
                        if let (Some(src), Some(pp)) =
                            (source, me.and_then(|m| self.game.world.get::<&Position>(m).ok().map(|p| p.0)))
                        {
                            if let Ok(sp) = self.game.world.get::<&Position>(src) {
                                self.hud.damage_marks.push(((sp.0 - pp).angle(), 1.5));
                            }
                        }
                    }
                }
                GameEvent::Explosion { pos, radius } => {
                    self.effects.push(Effect::explosion(pos, radius));
                }
                GameEvent::Sfx { kind, pos } => {
                    match kind {
                        Sfx::ForcePush => {
                            let dir = Vec2::new(self.yaw.cos(), self.yaw.sin());
                            self.effects.push(Effect {
                                pos,
                                age: 0.0,
                                life: 0.45,
                                radius: 8.0,
                                kind: EffectKind::Push { dir },
                            });
                        }
                        Sfx::Sensor => {
                            self.effects.push(Effect {
                                pos,
                                age: 0.0,
                                life: 0.9,
                                radius: 45.0,
                                kind: EffectKind::Ring { colour: 0xFF4040 },
                            });
                        }
                        Sfx::Rally => {
                            self.effects.push(Effect {
                                pos,
                                age: 0.0,
                                life: 0.7,
                                radius: 14.0,
                                kind: EffectKind::Ring { colour: 0xFFE070 },
                            });
                        }
                        _ => {}
                    }
                }
                GameEvent::PickedUp { unit, kind } if Some(unit) == me => {
                    let (msg, col) = match kind {
                        PickupKind::Health => ("HEALTH PACK", 0x60FF80),
                        PickupKind::Ammo => ("AMMO PACK", 0x60C0FF),
                    };
                    self.hud.push_feed(msg.into(), col);
                }
                GameEvent::VehicleDestroyed { killer, .. } => {
                    let who = killer.map_or("A TANK".to_string(), |k| self.game.callsign(k));
                    self.hud.push_feed(format!("{who} DESTROYED A HOVER TANK"), 0xFFB050);
                }
                GameEvent::PostCaptured { post, team } => self.hud.push_feed(
                    format!(
                        "{} CAPTURED {}",
                        TEAM_NAMES[team as usize].to_uppercase(),
                        self.game.map.posts[post].name.to_uppercase()
                    ),
                    TEAM_COLOR[team as usize],
                ),
                GameEvent::PostNeutralized { post, previous } => self.hud.push_feed(
                    format!(
                        "{} LOST {}",
                        TEAM_NAMES[previous as usize].to_uppercase(),
                        self.game.map.posts[post].name.to_uppercase()
                    ),
                    0x9AA3AF,
                ),
                GameEvent::ForceReady { unit } => {
                    if self.game.player == Some(unit) {
                        self.force_offer = true;
                        self.hud.push_feed(
                            "FORCE UNLOCKED — PRESS ENTER OR Y TO BECOME FORCE USER".into(),
                            0xC4A0FF,
                        );
                    }
                }
                GameEvent::ClassChanged { unit, class } => {
                    if self.game.player == Some(unit) {
                        self.hud.push_feed(
                            format!("NOW {}", def(class).name.to_uppercase()),
                            0x9AD1FF,
                        );
                    }
                }
                GameEvent::MatchEnded(_) => {}
                _ => {}
            }
        }
        self.effects.iter_mut().for_each(|e| e.age += dt);
        self.effects.retain(|e| e.age < e.life);
        self.hud.tick(dt);
        self.hud.paused = self.paused;
    }

    fn build_camera(&mut self, dt: f32) -> (Option<Entity>, Option<GunView>) {
        let (w, h) = (self.canvas.w(), self.canvas.h());
        let game = &self.game;
        let life = self.player_life();
        let mut hide = None;
        let mut gun = None;
        let clip = |pivot: Vec3, wanted: Vec3| match game.map.ray_hit(pivot, wanted) {
            Some(t) => pivot + (wanted - pivot) * (t * 0.85),
            None => wanted,
        };
        // FOV shrinks when zoomed
        let fov = self.opts.fov * (1.0 - self.game.config.tuning.zoom_fov_factor * self.zoom);
        let (pos, yaw, pitch) = match (game.player, life) {
            (Some(pe), Some(Life::Alive)) => {
                let eye = game.eye_of(pe).unwrap(); // already lowered while rolling
                if self.third {
                    let dir = Vec3::from_angles(self.yaw, self.pitch);
                    let right = Vec3::new(-self.yaw.sin(), self.yaw.cos(), 0.0);
                    let tun = &game.config.tuning;
                    let wanted = eye - dir * tun.third_person_dist + right * tun.third_person_shoulder + Vec3::new(0.0, 0.0, 0.35);
                    (clip(eye, wanted), self.yaw, self.pitch)
                } else {
                    hide = Some(pe);
                    let class = game.world.get::<&Class>(pe).unwrap().0;
                    let team = game.team_of(pe).unwrap_or(0);
                    let cd = game.world.get::<&Cooldowns>(pe).map(|c| c.weapon).unwrap_or(0.0);
                    let wd = def(class).weapon;
                    let st = game.world.get::<&Status>(pe).ok();
                    let ammo = game.world.get::<&Ammo>(pe).ok();
                    let overdrive = st.as_ref().map_or(false, |s| s.overdrive > 0.0);
                    let reload = ammo.and_then(|a| {
                        if a.reload > 0.0 {
                            let dur = wd.reload * if overdrive { 0.5 } else { 1.0 };
                            Some((1.0 - a.reload / dur).clamp(0.0, 1.0))
                        } else {
                            None
                        }
                    });
                    let swing = st.as_ref().map_or(0.0, |s| s.swing);
                    gun = Some(GunView {
                        class,
                        team,
                        kick: (cd / wd.cooldown).clamp(0.0, 1.0),
                        flash: cd > wd.cooldown - 0.05,
                        bob: self.bob,
                        reload,
                        swing,
                        zoom: self.zoom,
                    });
                    (eye, self.yaw, self.pitch)
                }
            }
            (Some(_), Some(Life::Seated { vehicle })) => {
                let p = game.world.get::<&Position>(vehicle).map(|p| p.0).unwrap_or(Vec2::ZERO);
                let z = game.world.get::<&Body>(vehicle).map(|b| b.z).unwrap_or(0.0);
                let pivot = Vec3::from_xy(p, z + HOVER_TANK.hover + 2.6);
                let dir = Vec3::from_angles(self.yaw, self.pitch.clamp(-0.6, 0.5));
                (
                    clip(pivot, pivot - dir * 10.5 + Vec3::new(0.0, 0.0, 2.2)),
                    self.yaw,
                    self.pitch.clamp(-0.6, 0.5) - 0.12,
                )
            }
            (Some(pe), Some(Life::Dead { .. })) => {
                let p = game.world.get::<&Position>(pe).map(|p| p.0).unwrap_or(Vec2::ZERO);
                let z = game.world.get::<&Body>(pe).map(|b| b.z).unwrap_or(0.0);
                self.yaw += dt * game.config.tuning.death_orbit_speed;
                let pivot = Vec3::from_xy(p, z + 1.2);
                let dir = Vec3::from_angles(self.yaw, -0.45);
                (clip(pivot, pivot - dir * 5.5), self.yaw, -0.45)
            }
            _ => {
                let (mw, mh) = (game.map.w as f32, game.map.h as f32);
                let speed = if self.keys.held(KeyCode::ShiftLeft) { 60.0 } else { 20.0 };
                let f = Vec3::from_angles(self.yaw, self.pitch);
                let r = Vec3::new(-self.yaw.sin(), self.yaw.cos(), 0.0);
                let mut v = Vec3::ZERO;
                if self.keys.held(KeyCode::KeyW) {
                    v += f;
                }
                if self.keys.held(KeyCode::KeyS) {
                    v += -f;
                }
                if self.keys.held(KeyCode::KeyD) {
                    v += r;
                }
                if self.keys.held(KeyCode::KeyA) {
                    v += -r;
                }
                if self.keys.held(KeyCode::Space) {
                    v += Vec3::new(0.0, 0.0, 1.0);
                }
                if self.keys.held(KeyCode::ControlLeft) || self.keys.held(KeyCode::KeyC) {
                    v += Vec3::new(0.0, 0.0, -1.0);
                }
                self.free_cam += v * (speed * dt);
                self.free_cam.x = self.free_cam.x.clamp(-10.0, mw + 10.0);
                self.free_cam.y = self.free_cam.y.clamp(-10.0, mh + 10.0);
                self.free_cam.z = self.free_cam.z.clamp(1.5, 120.0);
                (self.free_cam, self.yaw, self.pitch)
            }
        };
        self.cam = Camera::new(pos, yaw, pitch, fov, w, h);
        let _ = EYE_HEIGHT;
        (hide, gun)
    }

    fn render(&mut self, dt: f32) {
        let (hide, gun) = self.build_camera(dt);
        let opts = ViewOpts {
            hide,
            time: self.game.time,
            gun,
        };
        scene::render_world(&mut self.canvas, &self.cache, &self.game, &self.cam, &opts, &self.effects);
        hud3d::draw_hud(&mut self.canvas.fb, &self.game, &self.cam, &self.hud, self.game.player);
    }
}

fn set_grab(window: &Window, on: bool) -> bool {
    if on {
        let ok = window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
            .is_ok();
        window.set_cursor_visible(!ok);
        ok
    } else {
        let _ = window.set_cursor_grab(CursorGrabMode::None);
        window.set_cursor_visible(true);
        false
    }
}

fn main() {
    let opts = parse();
    let selftest = opts.selftest;
    let screenshot = opts.screenshot.clone();
    let board = opts.board_tank;
    let (ww, wh) = opts.res;
    let mut app = App::new(opts);

    let event_loop = match EventLoop::new() {
        Ok(e) => e,
        Err(e) => {
            eprintln!(
                "could not open a window: {e}\n(no display? try the headless `sim` / `shot` binaries, or run under xvfb)"
            );
            std::process::exit(1);
        }
    };
    let window = Rc::new(
        WindowBuilder::new()
            .with_title("holofront")
            .with_inner_size(LogicalSize::new(ww as f64, wh as f64))
            .build(&event_loop)
            .expect("window"),
    );
    let context = softbuffer::Context::new(window.clone()).expect("softbuffer context");
    let mut surface = softbuffer::Surface::new(&context, window.clone()).expect("softbuffer surface");
    let size = window.inner_size();
    app.resize_canvas(size.width as usize, size.height as usize);
    if selftest.is_none() {
        app.grabbed = set_grab(&window, true);
    }

    if board {
        app.pending.interact = true;
    }

    let mut next_frame = Instant::now();
    let mut last = Instant::now();
    let mut x_map: Vec<u32> = Vec::new();
    let sens_base = app.opts.sens; // mouse_sens_base applied per-frame from tuning

    event_loop
        .run(move |event, elwt| {
            elwt.set_control_flow(ControlFlow::Poll);
            match event {
                Event::DeviceEvent {
                    event: DeviceEvent::MouseMotion { delta },
                    ..
                } => {
                    if app.grabbed && !app.paused {
                        let tun = &app.game.config.tuning;
                        let k = sens_base * tun.mouse_sens_base * (1.0 - tun.zoom_sens_scale * app.zoom);
                        app.yaw += delta.0 as f32 * k;
                        app.pitch = (app.pitch - delta.1 as f32 * k).clamp(-tun.pitch_limit, tun.pitch_limit);
                    }
                }
                Event::WindowEvent { event, .. } => match event {
                    WindowEvent::CloseRequested => elwt.exit(),
                    WindowEvent::Resized(s) => app.resize_canvas(s.width as usize, s.height as usize),
                    WindowEvent::Focused(false) => {
                        app.grabbed = set_grab(&window, false);
                        app.paused = selftest.is_none();
                    }
                    WindowEvent::KeyboardInput { event, .. } => {
                        if event.state == ElementState::Pressed && !event.repeat {
                            // Logical keys: more reliable for Y / Enter across layouts.
                            match &event.logical_key {
                                winit::keyboard::Key::Character(c)
                                    if c.eq_ignore_ascii_case("y") && app.force_offer =>
                                {
                                    app.pending.force_accept = true;
                                }
                                winit::keyboard::Key::Named(winit::keyboard::NamedKey::Enter)
                                    if app.force_offer =>
                                {
                                    app.pending.force_accept = true;
                                }
                                _ => {}
                            }
                        }
                        if let PhysicalKey::Code(code) = event.physical_key {
                            if event.state == ElementState::Pressed && !event.repeat {
                                app.keys.down.insert(code);
                                app.keys.pressed.insert(code);
                                if matches!(code, KeyCode::KeyY | KeyCode::Enter | KeyCode::NumpadEnter)
                                    && app.force_offer
                                {
                                    app.pending.force_accept = true;
                                }
                                if code == KeyCode::Escape {
                                    if app.grabbed || !app.paused {
                                        app.grabbed = set_grab(&window, false);
                                        app.paused = true;
                                    } else {
                                        elwt.exit();
                                    }
                                }
                            } else if event.state == ElementState::Released {
                                app.keys.down.remove(&code);
                            }
                        }
                    }
                    WindowEvent::MouseInput { state, button, .. } => {
                        let down = state == ElementState::Pressed;
                        match button {
                            MouseButton::Left => {
                                app.lmb = down;
                                if down && !app.grabbed && selftest.is_none() {
                                    app.grabbed = set_grab(&window, true);
                                    app.paused = false;
                                }
                            }
                            MouseButton::Right => {
                                app.rmb = down;
                                if down {
                                    app.pending.ability = true;
                                }
                            }
                            MouseButton::Middle => {
                                app.mmb = down;
                                if down {
                                    app.mmb_edge = true;
                                }
                            }
                            _ => {}
                        }
                    }
                    WindowEvent::RedrawRequested => {}
                    _ => {}
                },
                Event::AboutToWait => {
                    let now = Instant::now();
                    if now < next_frame {
                        return;
                    }
                    next_frame = now + Duration::from_micros(16_000);
                    let dt = (now - last).as_secs_f32().min(0.05);
                    last = now;

                    // selftest scripted edges
                    if selftest.is_some() {
                        if app.frame == 30 {
                            app.keys.pressed.insert(KeyCode::KeyE);
                        }
                    }
                    app.update(dt);
                    app.keys.pressed.clear();
                    // keep rmb as level, but ability edge is consumed via pending
                    app.render(dt);
                    app.frame = app.frame.wrapping_add(1);

                    // present (nearest-neighbour upscale)
                    let size = window.inner_size();
                    if let (Some(nw), Some(nh)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
                        surface.resize(nw, nh).expect("resize surface");
                        let mut buf = surface.buffer_mut().expect("buffer");
                        let (cw, ch) = (app.canvas.w(), app.canvas.h());
                        let (bw, bh) = (size.width as usize, size.height as usize);
                        if x_map.len() != bw {
                            x_map = (0..bw).map(|x| (x * cw / bw).min(cw - 1) as u32).collect();
                        }
                        for y in 0..bh {
                            let sy = (y * ch / bh).min(ch - 1);
                            let src = &app.canvas.fb.px[sy * cw..(sy + 1) * cw];
                            let dst = &mut buf[y * bw..(y + 1) * bw];
                            for (d, &xm) in dst.iter_mut().zip(x_map.iter()) {
                                *d = src[xm as usize];
                            }
                        }
                        buf.present().expect("present");
                    }

                    if let Some(n) = selftest {
                        if app.frame >= n {
                            if let Some(path) = &screenshot {
                                png::write_png(path, app.canvas.w(), app.canvas.h(), &app.canvas.fb.px)
                                    .expect("write screenshot");
                                println!("screenshot written to {}", path.display());
                            }
                            let life = app.player_life();
                            println!(
                                "selftest ok: {} frames, t={:.1}s, tickets {:?}, player {:?}",
                                app.frame,
                                app.game.time,
                                app.game.tickets,
                                life.map(|l| match l {
                                    Life::Alive => "alive",
                                    Life::Seated { .. } => "driving",
                                    Life::Dead { .. } => "dead",
                                })
                            );
                            elwt.exit();
                        }
                    }
                    window.request_redraw();
                }
                _ => {}
            }
        })
        .expect("event loop");
}
