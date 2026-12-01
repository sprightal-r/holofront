//! Procedural audio. Everything is synthesised from code at start-up - no sound files.
//!
//! Layers (each testable without a sound card):
//!  * `Bank`      - every sound effect rendered to a mono sample buffer.
//!  * `Mixer`     - polyphonic voices with gain/pan, pitch, looping and a soft limiter.
//!  * `spatial`   - distance attenuation, stereo panning and distance muffling.
//!  * `Director`  - turns simulation events and world state into mixer commands.
//!  * `backend`   - (feature `audio`) plays the mixer through the default output device.

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use hecs::Entity;

use crate::classes::*;
use crate::components::*;
use crate::game::{Event, Game, Sfx};
use crate::math::Vec3;
use crate::rng::Rng;

pub const SAMPLE_RATE: u32 = 44_100;
const SR: f32 = SAMPLE_RATE as f32;
pub const MAX_VOICES: usize = 64;

// ====================================================================== the sound list

macro_rules! sounds {
    ($($name:ident),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Sound { $($name),* }
        impl Sound {
            pub const ALL: &'static [Sound] = &[$(Sound::$name),*];
            pub fn name(self) -> &'static str { match self { $(Sound::$name => stringify!($name)),* } }
        }
    };
}

sounds!(
    ShotPulse, ShotRepeater, ShotPistol, ShotTwin, ShotSilent, ShotScatter, ShotSniper, ShotRocket, TankCannon,
    Explosion, ExplosionBig, GrenadeThrow, GrenadeBounce, ReloadStart, ReloadDone, DryFire,
    Roll, Jump, FootstepA, FootstepB, HitMarker, Headshot, Hurt, Death, CaptureUs, CaptureThem,
    MineDrop, Dash, Shield, Cloak, Overdrive, Sensor, Rally, ForcePush, ForceLeap,
    SwordSwing, SwordHit, Deflect, PickupHealth, PickupAmmo, Spawn, UiClick, UiDeny, BoltWhizz,
    // loops
    TankEngine, SwordHum, Wind,
);

impl Sound {
    pub fn is_loop(self) -> bool {
        matches!(self, Sound::TankEngine | Sound::SwordHum | Sound::Wind)
    }
    fn index(self) -> usize {
        Sound::ALL.iter().position(|s| *s == self).expect("listed")
    }
}

// ====================================================================== synthesis

#[derive(Clone, Copy)]
enum Wave {
    Sine,
    Saw,
    Square,
    Tri,
}

fn wave(w: Wave, ph: f32) -> f32 {
    let x = ph - ph.floor();
    match w {
        Wave::Sine => (x * TAU).sin(),
        Wave::Saw => 2.0 * x - 1.0,
        Wave::Square => {
            if x < 0.5 {
                1.0
            } else {
                -1.0
            }
        }
        Wave::Tri => 4.0 * (x - 0.5).abs() - 1.0,
    }
}

fn env(t: f32, attack: f32, decay: f32) -> f32 {
    (t / attack.max(1e-4)).min(1.0) * (-t / decay.max(1e-4)).exp()
}

fn buf(dur: f32, mut f: impl FnMut(f32) -> f32) -> Vec<f32> {
    let n = (dur * SR) as usize;
    (0..n).map(|i| f(i as f32 / SR)).collect()
}

/// A pitched tone gliding exponentially from `f0` to `f1`, with an attack/decay envelope.
fn tone(w: Wave, f0: f32, f1: f32, dur: f32, attack: f32, decay: f32) -> Vec<f32> {
    let mut ph = 0.0;
    buf(dur, |t| {
        let f = f0 * (f1 / f0).powf((t / dur).min(1.0));
        ph += f / SR;
        wave(w, ph) * env(t, attack, decay)
    })
}

/// White noise through a one-pole low-pass whose coefficient sweeps `lp0 -> lp1` (0..1).
fn noise(seed: u64, dur: f32, attack: f32, decay: f32, lp0: f32, lp1: f32) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let mut y = 0.0;
    buf(dur, |t| {
        let a = (lp0 + (lp1 - lp0) * (t / dur)).clamp(0.002, 1.0);
        y += a * ((rng.f32() * 2.0 - 1.0) - y);
        y * env(t, attack, decay)
    })
}

fn add(dst: &mut Vec<f32>, src: &[f32], gain: f32, at: f32) {
    let off = (at * SR) as usize;
    if dst.len() < off + src.len() {
        dst.resize(off + src.len(), 0.0);
    }
    for (i, s) in src.iter().enumerate() {
        dst[off + i] += s * gain;
    }
}

fn normalize(v: &mut [f32], peak: f32) {
    let m = v.iter().fold(0.0f32, |a, b| a.max(b.abs())).max(1e-6);
    let k = peak / m;
    for s in v.iter_mut() {
        *s *= k;
    }
    // 2 ms fades remove clicks at the edges
    let f = (0.002 * SR) as usize;
    let n = v.len();
    for i in 0..f.min(n / 2) {
        let g = i as f32 / f as f32;
        v[i] *= g;
        v[n - 1 - i] *= g;
    }
}

/// Make a buffer loop seamlessly by cross-fading its tail into its head.
fn make_loop(mut v: Vec<f32>, fade: usize) -> Vec<f32> {
    let n = v.len();
    let fade = fade.min(n / 3);
    for i in 0..fade {
        let t = i as f32 / fade as f32;
        v[i] = v[i] * t + v[n - fade + i] * (1.0 - t);
    }
    v.truncate(n - fade);
    v
}

fn echo(v: &mut Vec<f32>, taps: &[(f32, f32)]) {
    let dry = v.clone();
    for &(delay, gain) in taps {
        add(v, &dry, gain, delay);
    }
}

fn synth(sound: Sound) -> Vec<f32> {
    use Sound::*;
    let seed = 1000 + sound.index() as u64 * 7919;
    let mut v: Vec<f32> = match sound {
        ShotPulse => {
            let mut v = tone(Wave::Saw, 1900.0, 320.0, 0.14, 0.001, 0.045);
            add(&mut v, &noise(seed, 0.03, 0.0005, 0.01, 0.9, 0.4), 0.5, 0.0);
            v
        }
        ShotRepeater => {
            let mut v = tone(Wave::Square, 2700.0, 700.0, 0.08, 0.0008, 0.028);
            add(&mut v, &noise(seed, 0.02, 0.0004, 0.008, 0.9, 0.5), 0.35, 0.0);
            v
        }
        ShotPistol => tone(Wave::Saw, 1500.0, 520.0, 0.1, 0.001, 0.035),
        ShotTwin => {
            let mut v = tone(Wave::Saw, 950.0, 200.0, 0.16, 0.001, 0.06);
            add(&mut v, &tone(Wave::Sine, 90.0, 55.0, 0.15, 0.002, 0.06), 0.6, 0.0);
            v
        }
        ShotSilent => {
            let mut v = noise(seed, 0.12, 0.002, 0.04, 0.5, 0.06);
            add(&mut v, &tone(Wave::Sine, 380.0, 140.0, 0.1, 0.002, 0.035), 0.8, 0.0);
            v
        }
        ShotScatter => {
            let mut v = noise(seed, 0.22, 0.001, 0.07, 0.7, 0.08);
            add(&mut v, &tone(Wave::Sine, 120.0, 45.0, 0.2, 0.002, 0.08), 1.2, 0.0);
            v
        }
        ShotSniper => {
            let mut v = tone(Wave::Saw, 3200.0, 140.0, 0.3, 0.0008, 0.07);
            add(&mut v, &noise(seed, 0.25, 0.0008, 0.09, 0.8, 0.1), 0.9, 0.0);
            echo(&mut v, &[(0.09, 0.35), (0.2, 0.18), (0.36, 0.08)]);
            v
        }
        ShotRocket => {
            let mut v = noise(seed, 0.55, 0.06, 0.22, 0.15, 0.6);
            add(&mut v, &tone(Wave::Sine, 75.0, 38.0, 0.35, 0.004, 0.14), 1.0, 0.0);
            v
        }
        TankCannon => {
            let mut v = tone(Wave::Sine, 85.0, 32.0, 0.6, 0.002, 0.2);
            add(&mut v, &noise(seed, 0.5, 0.001, 0.16, 0.25, 0.02), 0.9, 0.0);
            echo(&mut v, &[(0.12, 0.25), (0.3, 0.1)]);
            v
        }
        Explosion => {
            let mut v = noise(seed, 1.1, 0.002, 0.3, 0.35, 0.012);
            add(&mut v, &tone(Wave::Sine, 62.0, 28.0, 0.8, 0.003, 0.3), 1.0, 0.0);
            v
        }
        ExplosionBig => {
            let mut v = noise(seed, 2.0, 0.004, 0.55, 0.3, 0.008);
            add(&mut v, &tone(Wave::Sine, 50.0, 22.0, 1.4, 0.004, 0.55), 1.2, 0.0);
            add(&mut v, &noise(seed + 1, 0.5, 0.0, 0.1, 0.9, 0.2), 0.5, 0.0);
            echo(&mut v, &[(0.18, 0.3), (0.42, 0.15)]);
            v
        }
        GrenadeThrow => noise(seed, 0.25, 0.04, 0.09, 0.08, 0.5),
        GrenadeBounce => {
            let mut v = tone(Wave::Tri, 950.0, 520.0, 0.07, 0.0005, 0.02);
            add(&mut v, &noise(seed, 0.03, 0.0003, 0.008, 0.8, 0.5), 0.6, 0.0);
            v
        }
        ReloadStart => {
            let mut v = noise(seed, 0.04, 0.0003, 0.01, 0.9, 0.4);
            add(&mut v, &noise(seed + 1, 0.16, 0.01, 0.06, 0.3, 0.6), 0.5, 0.05);
            add(&mut v, &noise(seed + 2, 0.05, 0.0003, 0.012, 0.7, 0.3), 0.9, 0.2);
            v
        }
        ReloadDone => {
            let mut v = tone(Wave::Sine, 320.0, 120.0, 0.1, 0.0005, 0.03);
            add(&mut v, &noise(seed, 0.06, 0.0003, 0.015, 0.8, 0.3), 0.8, 0.0);
            v
        }
        DryFire => noise(seed, 0.05, 0.0002, 0.01, 0.95, 0.5),
        Roll => {
            let mut v = noise(seed, 0.5, 0.08, 0.18, 0.12, 0.35);
            add(&mut v, &tone(Wave::Sine, 90.0, 50.0, 0.12, 0.002, 0.05), 0.9, 0.38);
            v
        }
        Jump => noise(seed, 0.16, 0.02, 0.06, 0.1, 0.4),
        FootstepA => {
            let mut v = noise(seed, 0.09, 0.002, 0.025, 0.25, 0.08);
            add(&mut v, &tone(Wave::Sine, 100.0, 60.0, 0.08, 0.002, 0.03), 0.8, 0.0);
            v
        }
        FootstepB => {
            let mut v = noise(seed, 0.09, 0.002, 0.025, 0.35, 0.1);
            add(&mut v, &tone(Wave::Sine, 120.0, 70.0, 0.08, 0.002, 0.03), 0.7, 0.0);
            v
        }
        HitMarker => tone(Wave::Sine, 2300.0, 2100.0, 0.05, 0.0005, 0.015),
        Headshot => {
            let mut v = tone(Wave::Sine, 1800.0, 1750.0, 0.18, 0.0005, 0.06);
            add(&mut v, &tone(Wave::Sine, 2700.0, 2650.0, 0.18, 0.0005, 0.05), 0.7, 0.0);
            v
        }
        Hurt => {
            let mut v = tone(Wave::Saw, 230.0, 110.0, 0.2, 0.004, 0.08);
            add(&mut v, &noise(seed, 0.12, 0.001, 0.04, 0.5, 0.2), 0.6, 0.0);
            v
        }
        Death => {
            let mut v = tone(Wave::Saw, 420.0, 55.0, 0.7, 0.005, 0.3);
            add(&mut v, &noise(seed, 0.5, 0.01, 0.2, 0.4, 0.05), 0.5, 0.05);
            v
        }
        CaptureUs => {
            let mut v = Vec::new();
            for (i, f) in [523.25, 659.25, 783.99, 1046.5].iter().enumerate() {
                add(&mut v, &tone(Wave::Tri, *f, *f, 0.3, 0.004, 0.12), 1.0, i as f32 * 0.11);
            }
            v
        }
        CaptureThem => {
            let mut v = Vec::new();
            for (i, f) in [392.0, 329.63, 261.63].iter().enumerate() {
                add(&mut v, &tone(Wave::Square, *f, *f, 0.3, 0.004, 0.14), 0.5, i as f32 * 0.14);
            }
            v
        }
        MineDrop => {
            let mut v = tone(Wave::Square, 1200.0, 1200.0, 0.06, 0.0005, 0.03);
            add(&mut v, &tone(Wave::Square, 1200.0, 1200.0, 0.06, 0.0005, 0.03), 1.0, 0.12);
            v
        }
        Dash => noise(seed, 0.3, 0.02, 0.1, 0.05, 0.7),
        Shield => {
            let mut v = tone(Wave::Sine, 300.0, 900.0, 0.5, 0.05, 0.2);
            add(&mut v, &tone(Wave::Tri, 600.0, 1800.0, 0.5, 0.05, 0.15), 0.4, 0.0);
            v
        }
        Cloak => {
            let mut v = tone(Wave::Sine, 1300.0, 260.0, 0.6, 0.02, 0.25);
            add(&mut v, &noise(seed, 0.5, 0.05, 0.2, 0.6, 0.05), 0.3, 0.0);
            v
        }
        Overdrive => {
            let mut v = tone(Wave::Saw, 140.0, 620.0, 0.55, 0.05, 0.3);
            add(&mut v, &tone(Wave::Square, 70.0, 310.0, 0.55, 0.05, 0.3), 0.5, 0.0);
            v
        }
        Sensor => {
            let mut v = tone(Wave::Sine, 1500.0, 1500.0, 0.8, 0.002, 0.25);
            echo(&mut v, &[(0.18, 0.4), (0.36, 0.2), (0.54, 0.1)]);
            v
        }
        Rally => {
            let mut v = tone(Wave::Saw, 220.0, 220.0, 0.7, 0.06, 0.4);
            add(&mut v, &tone(Wave::Saw, 330.0, 330.0, 0.7, 0.06, 0.4), 0.7, 0.0);
            add(&mut v, &tone(Wave::Saw, 440.0, 440.0, 0.7, 0.06, 0.4), 0.5, 0.0);
            v
        }
        ForcePush => {
            let mut v = tone(Wave::Sine, 95.0, 36.0, 0.6, 0.004, 0.25);
            add(&mut v, &noise(seed, 0.5, 0.01, 0.2, 0.1, 0.02), 1.1, 0.0);
            v
        }
        ForceLeap => {
            let mut v = noise(seed, 0.45, 0.05, 0.2, 0.05, 0.5);
            add(&mut v, &tone(Wave::Sine, 200.0, 520.0, 0.35, 0.03, 0.2), 0.7, 0.0);
            v
        }
        SwordSwing => {
            let mut v = tone(Wave::Sine, 280.0, 760.0, 0.32, 0.02, 0.14);
            add(&mut v, &noise(seed, 0.3, 0.02, 0.1, 0.7, 0.3), 0.35, 0.0);
            v
        }
        SwordHit => {
            let mut v = noise(seed, 0.2, 0.0005, 0.05, 0.9, 0.3);
            add(&mut v, &tone(Wave::Saw, 820.0, 780.0, 0.2, 0.0005, 0.06), 0.5, 0.0);
            v
        }
        Deflect => {
            let mut v = tone(Wave::Sine, 2500.0, 1200.0, 0.22, 0.0005, 0.06);
            add(&mut v, &noise(seed, 0.12, 0.0004, 0.03, 0.9, 0.5), 0.5, 0.0);
            v
        }
        PickupHealth => {
            let mut v = tone(Wave::Sine, 700.0, 700.0, 0.2, 0.003, 0.08);
            add(&mut v, &tone(Wave::Sine, 930.0, 930.0, 0.3, 0.003, 0.12), 1.0, 0.1);
            v
        }
        PickupAmmo => {
            let mut v = noise(seed, 0.05, 0.0003, 0.012, 0.9, 0.4);
            add(&mut v, &tone(Wave::Tri, 520.0, 520.0, 0.22, 0.003, 0.1), 0.8, 0.04);
            v
        }
        Spawn => tone(Wave::Sine, 300.0, 1300.0, 0.5, 0.04, 0.22),
        UiClick => tone(Wave::Sine, 1100.0, 1000.0, 0.05, 0.0005, 0.015),
        UiDeny => tone(Wave::Square, 200.0, 170.0, 0.14, 0.002, 0.08),
        BoltWhizz => noise(seed, 0.14, 0.02, 0.05, 0.25, 0.8),
        // ---- loops (built from whole cycles, then cross-faded)
        TankEngine => {
            let mut v = buf(1.2, |t| {
                let am = 0.75 + 0.25 * (t * TAU * 10.0 / 1.2 * 1.2).sin();
                (wave(Wave::Saw, 45.0 * t) * 0.6 + wave(Wave::Sine, 90.0 * t) * 0.5 + wave(Wave::Saw, 135.0 * t) * 0.15) * am
            });
            add(&mut v, &noise(seed, 1.2, 0.0001, 100.0, 0.04, 0.04), 0.5, 0.0);
            make_loop(v, 2000)
        }
        SwordHum => {
            let v = buf(0.5, |t| {
                let am = 0.8 + 0.2 * (t * TAU * 8.0).sin();
                (wave(Wave::Sine, 110.0 * t) * 0.7 + wave(Wave::Sine, 220.0 * t) * 0.4 + wave(Wave::Saw, 330.0 * t) * 0.1) * am
            });
            make_loop(v, 800)
        }
        Wind => {
            let v = noise(seed, 5.0, 0.0001, 1000.0, 0.03, 0.03);
            let n = v.len();
            let v: Vec<f32> = v.iter().enumerate().map(|(i, s)| s * (0.65 + 0.35 * ((i as f32 / n as f32) * TAU * 2.0).sin())).collect();
            make_loop(v, 8000)
        }
    };
    let peak = match sound {
        Wind => 0.5,
        TankEngine | SwordHum => 0.6,
        FootstepA | FootstepB => 0.5,
        Explosion | ExplosionBig | TankCannon | ShotScatter | ShotRocket | ForcePush => 0.95,
        HitMarker | UiClick | Headshot | PickupHealth | PickupAmmo | CaptureUs | CaptureThem => 0.7,
        _ => 0.85,
    };
    if sound.is_loop() {
        // loops are already seamless: scale only
        let m = v.iter().fold(0.0f32, |a, b| a.max(b.abs())).max(1e-6);
        v.iter_mut().for_each(|s| *s *= peak / m);
    } else {
        normalize(&mut v, peak);
    }
    v
}

/// Every effect, rendered once at start-up.
pub struct Bank {
    sounds: Vec<Arc<Vec<f32>>>,
}

impl Bank {
    pub fn synthesize() -> Bank {
        Bank { sounds: Sound::ALL.iter().map(|s| Arc::new(synth(*s))).collect() }
    }
    pub fn get(&self, s: Sound) -> &Arc<Vec<f32>> {
        &self.sounds[s.index()]
    }
}

/// Write mono 16-bit PCM as a WAV file (for inspecting the synthesised sounds).
pub fn write_wav(path: &std::path::Path, samples: &[f32], rate: u32) -> std::io::Result<()> {
    use std::io::Write;
    let data: Vec<u8> = samples.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
    let mut f = std::fs::File::create(path)?;
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data.len() as u32).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&rate.to_le_bytes())?;
    f.write_all(&(rate * 2).to_le_bytes())?;
    f.write_all(&2u16.to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&(data.len() as u32).to_le_bytes())?;
    f.write_all(&data)
}

// ====================================================================== mixer

#[derive(Clone, Debug)]
pub enum Cmd {
    /// One-shot with left/right gains, a pitch multiplier and a low-pass coefficient (1 = open).
    Play { sound: Sound, gl: f32, gr: f32, pitch: f32, lp: f32 },
    /// A looping voice identified by `key`; send it every frame while it should keep playing.
    Loop { key: u64, sound: Sound, gl: f32, gr: f32, pitch: f32, lp: f32 },
    Master(f32),
}

struct Voice {
    buf: Arc<Vec<f32>>,
    pos: f32,
    rate: f32,
    gl: f32,
    gr: f32,
    tgl: f32,
    tgr: f32,
    looping: bool,
    lp: f32,
    lp_state: f32,
    key: Option<u64>,
    /// Seconds until an un-refreshed loop starts fading out.
    ttl: f32,
}

pub struct Mixer {
    bank: Arc<Bank>,
    voices: Vec<Voice>,
    /// Bank sample rate / device sample rate.
    rate_scale: f32,
    master: f32,
    device_rate: f32,
}

impl Mixer {
    pub fn new(bank: Arc<Bank>, device_rate: u32) -> Mixer {
        Mixer { bank, voices: Vec::new(), rate_scale: SAMPLE_RATE as f32 / device_rate as f32, master: 0.9, device_rate: device_rate as f32 }
    }

    pub fn active_voices(&self) -> usize {
        self.voices.len()
    }

    pub fn apply(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Master(m) => self.master = m.clamp(0.0, 2.0),
            Cmd::Play { sound, gl, gr, pitch, lp } => {
                let v = Voice { buf: self.bank.get(sound).clone(), pos: 0.0, rate: pitch, gl, gr, tgl: gl, tgr: gr, looping: false, lp, lp_state: 0.0, key: None, ttl: f32::INFINITY };
                self.insert(v);
            }
            Cmd::Loop { key, sound, gl, gr, pitch, lp } => {
                if let Some(v) = self.voices.iter_mut().find(|v| v.key == Some(key)) {
                    v.tgl = gl;
                    v.tgr = gr;
                    v.rate = pitch;
                    v.lp = lp;
                    v.ttl = 0.25;
                } else {
                    let v = Voice { buf: self.bank.get(sound).clone(), pos: 0.0, rate: pitch, gl: 0.0, gr: 0.0, tgl: gl, tgr: gr, looping: true, lp, lp_state: 0.0, key: Some(key), ttl: 0.25 };
                    self.insert(v);
                }
            }
        }
    }

    /// Add a voice; when full, steal the quietest voice if the newcomer is louder.
    fn insert(&mut self, v: Voice) {
        if self.voices.len() < MAX_VOICES {
            self.voices.push(v);
            return;
        }
        let loud = |v: &Voice| v.tgl.max(v.tgr);
        if let Some((i, q)) = self.voices.iter().enumerate().filter(|(_, x)| !x.looping).min_by(|a, b| loud(a.1).total_cmp(&loud(b.1))) {
            if loud(q) < loud(&v) {
                self.voices[i] = v;
            }
        }
    }

    /// Render interleaved stereo frames into `out` (length = 2 * frames), overwriting it.
    pub fn render(&mut self, out: &mut [f32]) {
        out.iter_mut().for_each(|s| *s = 0.0);
        let frames = out.len() / 2;
        let block_s = frames as f32 / self.device_rate;
        for v in self.voices.iter_mut() {
            if v.looping {
                v.ttl -= block_s;
                if v.ttl <= 0.0 {
                    v.tgl = 0.0;
                    v.tgr = 0.0;
                }
            }
            let step = v.rate * self.rate_scale;
            let n = v.buf.len();
            let smooth = if v.looping { 0.002 } else { 0.0 };
            for f in 0..frames {
                let i = v.pos as usize;
                if i + 1 >= n && !v.looping {
                    v.pos = n as f32;
                    break;
                }
                let frac = v.pos - i as f32;
                let (a, b) = (v.buf[i % n], v.buf[(i + 1) % n]);
                let mut s = a + (b - a) * frac;
                v.lp_state += v.lp * (s - v.lp_state);
                s = v.lp_state;
                if smooth > 0.0 {
                    v.gl += (v.tgl - v.gl) * smooth;
                    v.gr += (v.tgr - v.gr) * smooth;
                }
                out[2 * f] += s * v.gl;
                out[2 * f + 1] += s * v.gr;
                v.pos += step;
                if v.looping && v.pos >= n as f32 {
                    v.pos -= n as f32;
                }
            }
        }
        self.voices.retain(|v| if v.looping { !(v.ttl <= 0.0 && v.gl.max(v.gr) < 0.002) } else { (v.pos as usize) + 1 < v.buf.len() });
        // soft limiter
        for s in out.iter_mut() {
            *s = (*s * self.master).tanh();
        }
    }
}

// ====================================================================== spatial sound

#[derive(Clone, Copy, Debug)]
pub struct Listener {
    pub pos: Vec3,
    /// Facing (radians, 0 = +x); the right ear is toward +yaw.
    pub yaw: f32,
}

/// Distance attenuation + stereo pan + distance muffling for a source at `src`.
/// Returns `(left gain, right gain, low-pass coefficient)`, or `None` when out of earshot.
pub fn spatial(l: &Listener, src: Vec3, gain: f32, ref_dist: f32, max_dist: f32) -> Option<(f32, f32, f32)> {
    let d = src - l.pos;
    let dist = d.len();
    if dist > max_dist {
        return None;
    }
    let att = ref_dist / (ref_dist + (dist - ref_dist).max(0.0)) * (1.0 - smooth01(0.7 * max_dist, max_dist, dist));
    let right = Vec3::new(-l.yaw.sin(), l.yaw.cos(), 0.0);
    let flat = Vec3::new(d.x, d.y, 0.0);
    let pan = if flat.len() < 0.6 { 0.0 } else { right.dot(flat.norm()).clamp(-1.0, 1.0) };
    let ang = (pan + 1.0) * PI / 4.0;
    let g = gain * att;
    let lp = (1.0 - 0.92 * (dist / 140.0).clamp(0.0, 1.0)).max(0.07);
    Some((g * ang.cos(), g * ang.sin(), lp))
}

fn smooth01(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// ====================================================================== the director

fn weapon_sound(name: &str) -> Sound {
    match name {
        "Pulse Rifle" => Sound::ShotPulse,
        "Repeater" => Sound::ShotRepeater,
        "Burst Pistols" => Sound::ShotPistol,
        "Twin Blaster" => Sound::ShotTwin,
        "Silent Carbine" => Sound::ShotSilent,
        "Scatter Carbine" => Sound::ShotScatter,
        "Long Rifle" => Sound::ShotSniper,
        "Rocket Launcher" => Sound::ShotRocket,
        "Tank Cannon" => Sound::TankCannon,
        _ => Sound::ShotPulse,
    }
}

const KEY_WIND: u64 = 1;
const KEY_ENGINE: u64 = 1 << 40;
const KEY_HUM: u64 = 2 << 40;

/// Turns game events and world state into mixer commands for one listener.
pub struct Director {
    rng: Rng,
    cmds: Vec<Cmd>,
    /// distance walked since the last footstep, per unit
    stride: HashMap<Entity, f32>,
    step_flip: bool,
    whizzed: HashMap<Entity, f32>,
    shots_this_frame: u32,
    clock: f32,
}

impl Director {
    pub fn new(seed: u64) -> Director {
        Director { rng: Rng::new(seed), cmds: Vec::new(), stride: HashMap::new(), step_flip: false, whizzed: HashMap::new(), shots_this_frame: 0, clock: 0.0 }
    }

    pub fn begin_frame(&mut self) {
        self.shots_this_frame = 0;
    }

    pub fn take(&mut self) -> Vec<Cmd> {
        std::mem::take(&mut self.cmds)
    }

    fn jitter(&mut self, amount: f32) -> f32 {
        1.0 + self.rng.bell() * amount
    }

    /// Non-positional (UI, your own gun): centred.
    pub fn play_flat(&mut self, sound: Sound, gain: f32) {
        let pitch = self.jitter(0.03);
        self.cmds.push(Cmd::Play { sound, gl: gain * 0.707, gr: gain * 0.707, pitch, lp: 1.0 });
    }

    fn play_at(&mut self, l: &Listener, sound: Sound, at: Vec3, gain: f32, ref_dist: f32, max_dist: f32, jitter: f32) {
        if let Some((gl, gr, lp)) = spatial(l, at, gain, ref_dist, max_dist) {
            if gl.max(gr) > 0.004 {
                let pitch = self.jitter(jitter);
                self.cmds.push(Cmd::Play { sound, gl, gr, pitch, lp });
            }
        }
    }

    /// Sounds right at the player's body play centred; everything else is positional.
    pub fn handle_event(&mut self, game: &Game, ev: &Event, l: &Listener, me: Option<Entity>) {
        let me_pos = me.and_then(|m| game.world.get::<&Position>(m).ok().map(|p| p.0));
        let mine = |at: Vec3| me_pos.map_or(false, |p| (p - at.xy()).len() < 1.6 && (at.z - l.pos.z).abs() < 3.5);
        match ev {
            Event::Sfx { kind, pos } => {
                let own = mine(*pos);
                let (sound, gain, refd, maxd) = match kind {
                    Sfx::Shot(w) => {
                        self.shots_this_frame += 1;
                        if self.shots_this_frame > 14 && !own {
                            return; // thin out a firefight rather than clip
                        }
                        let s = weapon_sound(w);
                        let (g, r, m) = match s {
                            Sound::ShotSniper | Sound::ShotRocket => (0.9, 9.0, 220.0),
                            Sound::TankCannon => (1.0, 14.0, 260.0),
                            Sound::ShotScatter => (0.9, 8.0, 150.0),
                            Sound::ShotSilent => (0.5, 5.0, 70.0),
                            _ => (0.7, 7.0, 170.0),
                        };
                        (s, g, r, m)
                    }
                    Sfx::DryFire => (Sound::DryFire, 0.5, 3.0, 40.0),
                    Sfx::ReloadStart => (Sound::ReloadStart, 0.6, 3.0, 45.0),
                    Sfx::ReloadDone => (Sound::ReloadDone, 0.6, 3.0, 45.0),
                    Sfx::Roll => (Sound::Roll, 0.6, 3.0, 45.0),
                    Sfx::Jump => (Sound::Jump, 0.35, 3.0, 30.0),
                    Sfx::GrenadeThrow => (Sound::GrenadeThrow, 0.7, 5.0, 70.0),
                    Sfx::GrenadeBounce => (Sound::GrenadeBounce, 0.7, 4.0, 60.0),
                    Sfx::MineDrop => (Sound::MineDrop, 0.5, 3.0, 35.0),
                    Sfx::Dash => (Sound::Dash, 0.6, 4.0, 50.0),
                    Sfx::Shield => (Sound::Shield, 0.6, 4.0, 60.0),
                    Sfx::Cloak => (Sound::Cloak, 0.5, 4.0, 40.0),
                    Sfx::Overdrive => (Sound::Overdrive, 0.7, 5.0, 70.0),
                    Sfx::Sensor => (Sound::Sensor, 0.8, 8.0, 120.0),
                    Sfx::Rally => (Sound::Rally, 0.8, 8.0, 120.0),
                    Sfx::ForcePush => (Sound::ForcePush, 1.0, 8.0, 120.0),
                    Sfx::ForceLeap => (Sound::ForceLeap, 0.8, 6.0, 90.0),
                    Sfx::SwordSwing => (Sound::SwordSwing, 0.7, 4.0, 60.0),
                    Sfx::SwordHit => (Sound::SwordHit, 0.9, 4.0, 70.0),
                    Sfx::Deflect => (Sound::Deflect, 0.9, 4.0, 70.0),
                    Sfx::PickupHealth => (Sound::PickupHealth, 0.7, 3.0, 25.0),
                    Sfx::PickupAmmo => (Sound::PickupAmmo, 0.7, 3.0, 25.0),
                };
                if own {
                    self.play_flat(sound, gain * 0.8);
                } else {
                    self.play_at(l, sound, *pos, gain, refd, maxd, 0.05);
                }
            }
            Event::Explosion { pos, radius } => {
                let big = *radius >= 4.8;
                let (s, g) = if big { (Sound::ExplosionBig, 1.2) } else { (Sound::Explosion, 0.5 + 0.12 * radius) };
                self.play_at(l, s, *pos, g, 12.0, 300.0, 0.08);
            }
            Event::Damage { source, target, headshot, .. } => {
                if me.is_some() && *target == me.unwrap() {
                    self.play_flat(Sound::Hurt, 0.7);
                }
                if me.is_some() && *source == me {
                    self.play_flat(if *headshot { Sound::Headshot } else { Sound::HitMarker }, 0.7);
                }
            }
            Event::Kill { victim, .. } => {
                if Some(*victim) == me {
                    self.play_flat(Sound::Death, 0.9);
                }
            }
            Event::PostCaptured { team, .. } => {
                let mine_team = me.and_then(|m| game.team_of(m)).unwrap_or(0);
                self.play_flat(if *team == mine_team { Sound::CaptureUs } else { Sound::CaptureThem }, 0.8);
            }
            _ => {}
        }
    }

    /// Continuous sounds (engines, sword hum, wind), footsteps and bolt flybys.
    pub fn update(&mut self, game: &Game, l: &Listener, me: Option<Entity>, dt: f32) {
        self.clock += dt;
        // wind: always there, louder when high up
        let wind = 0.10 + 0.012 * (l.pos.z - 1.0).max(0.0).min(10.0);
        self.cmds.push(Cmd::Loop { key: KEY_WIND, sound: Sound::Wind, gl: wind, gr: wind, pitch: 1.0, lp: 1.0 });

        // hover tank engines
        for (e, (pos, body, v)) in game.world.query::<(&Position, &Body, &Vehicle)>().iter() {
            if v.hp <= 0.0 {
                continue;
            }
            let pitch = 0.75 + 0.7 * (v.speed.abs() / HOVER_TANK.max_speed).min(1.0);
            let key = KEY_ENGINE | e.to_bits().get() & 0xFFFF_FFFF;
            if v.driver.is_some() && v.driver == me {
                self.cmds.push(Cmd::Loop { key, sound: Sound::TankEngine, gl: 0.42, gr: 0.42, pitch, lp: 0.5 });
            } else if let Some((gl, gr, lp)) = spatial(l, Vec3::from_xy(pos.0, body.z + 1.0), 0.8, 9.0, 110.0) {
                if gl.max(gr) > 0.01 {
                    self.cmds.push(Cmd::Loop { key, sound: Sound::TankEngine, gl, gr, pitch, lp });
                }
            }
        }

        // sword hum and footsteps
        let mut steps: Vec<(Vec3, f32)> = Vec::new();
        for (e, (pos, body, vel, class, life)) in game.world.query::<(&Position, &Body, &Velocity, &Class, &Life)>().iter() {
            if !matches!(life, Life::Alive) {
                continue;
            }
            let at = Vec3::from_xy(pos.0, body.z + 1.0);
            let dist = (at - l.pos).len();
            if dist > 45.0 {
                self.stride.remove(&e);
                continue;
            }
            if class.0 == ClassId::Knight && dist < 30.0 {
                let key = KEY_HUM | e.to_bits().get() & 0xFFFF_FFFF;
                if Some(e) == me {
                    self.cmds.push(Cmd::Loop { key, sound: Sound::SwordHum, gl: 0.12, gr: 0.12, pitch: 1.0, lp: 0.6 });
                } else if let Some((gl, gr, lp)) = spatial(l, at, 0.3, 3.0, 30.0) {
                    self.cmds.push(Cmd::Loop { key, sound: Sound::SwordHum, gl, gr, pitch: 1.0, lp });
                }
            }
            let speed = vel.0.len();
            if body.grounded && speed > 1.5 && dist < 32.0 {
                let acc = self.stride.entry(e).or_insert(0.0);
                *acc += speed * dt;
                if *acc >= 1.9 {
                    *acc -= 1.9;
                    steps.push((at, if Some(e) == me { 0.0 } else { 1.0 }));
                }
            }
        }
        for (at, other) in steps {
            self.step_flip = !self.step_flip;
            let s = if self.step_flip { Sound::FootstepA } else { Sound::FootstepB };
            if other == 0.0 {
                self.play_flat(s, 0.22);
            } else {
                self.play_at(l, s, at, 0.28, 2.5, 30.0, 0.1);
            }
        }

        // bolts whizzing past
        self.whizzed.retain(|_, t| *t > self.clock);
        let me_team = me.and_then(|m| game.team_of(m));
        let mut whiz: Vec<(Entity, Vec3)> = Vec::new();
        for (e, (pos, body, pr)) in game.world.query::<(&Position, &Body, &Projectile)>().iter() {
            if pr.splash > 0.0 || Some(pr.owner) == me || Some(pr.team) == me_team && pr.team != 255 && false {
                continue;
            }
            let p = Vec3::from_xy(pos.0, body.z);
            if (p - l.pos).len() < 3.5 && !self.whizzed.contains_key(&e) {
                whiz.push((e, p));
            }
        }
        for (e, p) in whiz {
            self.whizzed.insert(e, self.clock + 1.0);
            self.play_at(l, Sound::BoltWhizz, p, 0.8, 2.0, 12.0, 0.12);
        }
    }
}

// ====================================================================== output backend

#[cfg(feature = "audio")]
pub mod backend {
    //! Plays the mixer through the default output device with `cpal`.
    use super::*;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::mpsc::{channel, Receiver, Sender};

    pub struct AudioOut {
        tx: Sender<Cmd>,
        _stream: cpal::Stream,
        pub device_rate: u32,
    }

    impl AudioOut {
        pub fn start() -> Result<AudioOut, String> {
            let host = cpal::default_host();
            let device = host.default_output_device().ok_or("no audio output device")?;
            let cfg = device.default_output_config().map_err(|e| e.to_string())?;
            let (rate, channels) = (cfg.sample_rate().0, cfg.channels() as usize);
            let (tx, rx) = channel::<Cmd>();
            let mixer = Mixer::new(Arc::new(Bank::synthesize()), rate);
            let err = |e| eprintln!("audio stream error: {e}");
            let stream = match cfg.sample_format() {
                cpal::SampleFormat::F32 => device.build_output_stream(&cfg.into(), make_callback::<f32>(mixer, rx, channels), err, None),
                cpal::SampleFormat::I16 => device.build_output_stream(&cfg.into(), make_callback::<i16>(mixer, rx, channels), err, None),
                cpal::SampleFormat::U16 => device.build_output_stream(&cfg.into(), make_callback::<u16>(mixer, rx, channels), err, None),
                other => return Err(format!("unsupported sample format {other:?}")),
            }
            .map_err(|e| e.to_string())?;
            stream.play().map_err(|e| e.to_string())?;
            Ok(AudioOut { tx, _stream: stream, device_rate: rate })
        }

        pub fn send(&self, cmds: Vec<Cmd>) {
            for c in cmds {
                let _ = self.tx.send(c);
            }
        }
    }

    fn make_callback<T: cpal::SizedSample + cpal::FromSample<f32>>(mut mixer: Mixer, rx: Receiver<Cmd>, channels: usize) -> impl FnMut(&mut [T], &cpal::OutputCallbackInfo) + Send + 'static {
        let mut scratch: Vec<f32> = Vec::new();
        move |data: &mut [T], _| {
            while let Ok(c) = rx.try_recv() {
                mixer.apply(c);
            }
            let frames = data.len() / channels.max(1);
            scratch.resize(frames * 2, 0.0);
            mixer.render(&mut scratch);
            for (f, frame) in data.chunks_mut(channels.max(1)).enumerate() {
                for (c, out) in frame.iter_mut().enumerate() {
                    let s = match c {
                        0 => scratch[2 * f],
                        1 => scratch[2 * f + 1],
                        _ => 0.0,
                    };
                    *out = T::from_sample(s);
                }
            }
        }
    }
}

// ====================================================================== tests

#[cfg(test)]
mod tests {
    use super::*;

    fn bank() -> Arc<Bank> {
        Arc::new(Bank::synthesize())
    }

    fn peak(v: &[f32]) -> f32 {
        v.iter().fold(0.0f32, |a, b| a.max(b.abs()))
    }
    fn rms(v: &[f32]) -> f32 {
        (v.iter().map(|x| x * x).sum::<f32>() / v.len().max(1) as f32).sqrt()
    }

    #[test]
    fn every_sound_is_finite_audible_and_not_clipping() {
        let b = bank();
        for &s in Sound::ALL {
            let v = b.get(s);
            assert!(v.len() > 500, "{} is {} samples", s.name(), v.len());
            assert!(v.iter().all(|x| x.is_finite()), "{} has NaN/inf", s.name());
            let p = peak(v);
            assert!((0.2..=1.0).contains(&p), "{} peak {p}", s.name());
            assert!(rms(v) > 0.01, "{} is nearly silent", s.name());
            let dc = v.iter().sum::<f32>() / v.len() as f32;
            assert!(dc.abs() < 0.08, "{} has DC offset {dc}", s.name());
        }
    }

    #[test]
    fn durations_make_sense() {
        let b = bank();
        let secs = |s: Sound| b.get(s).len() as f32 / SR;
        for s in [Sound::ShotPulse, Sound::ShotRepeater, Sound::ShotPistol, Sound::HitMarker, Sound::DryFire, Sound::GrenadeBounce] {
            assert!(secs(s) < 0.3, "{} too long: {}", s.name(), secs(s));
        }
        assert!(secs(Sound::ExplosionBig) > 1.5 && secs(Sound::Explosion) > 0.9);
        assert!(secs(Sound::ExplosionBig) > secs(Sound::Explosion));
        assert!(secs(Sound::TankCannon) > secs(Sound::ShotPulse));
    }

    #[test]
    fn explosions_have_far_more_low_end_than_blaster_shots() {
        // crude low-frequency energy: mean of a 200 Hz-ish moving average
        let b = bank();
        let low = |s: Sound| {
            let v = b.get(s);
            let w = 220;
            let sm: Vec<f32> = v.windows(w).step_by(w).map(|c| c.iter().sum::<f32>() / w as f32).collect();
            rms(&sm) / rms(v)
        };
        assert!(low(Sound::ExplosionBig) > 2.0 * low(Sound::ShotPulse), "{} vs {}", low(Sound::ExplosionBig), low(Sound::ShotPulse));
        assert!(low(Sound::Explosion) > low(Sound::ShotRepeater));
    }

    #[test]
    fn loops_are_seamless() {
        let b = bank();
        for s in [Sound::TankEngine, Sound::SwordHum, Sound::Wind] {
            let v = b.get(s);
            let (first, last) = (v[0], v[v.len() - 1]);
            let typical = rms(v) * 0.5 + 0.02;
            assert!((first - last).abs() < typical.max(0.1), "{}: edge jump {} vs level {}", s.name(), (first - last).abs(), typical);
        }
    }

    #[test]
    fn spatial_attenuates_pans_and_muffles() {
        let l = Listener { pos: Vec3::ZERO, yaw: 0.0 }; // facing +x, right ear toward +y
        let (nl, nr, nlp) = spatial(&l, Vec3::new(5.0, 0.0, 0.0), 1.0, 5.0, 100.0).unwrap();
        let (fl, fr, flp) = spatial(&l, Vec3::new(60.0, 0.0, 0.0), 1.0, 5.0, 100.0).unwrap();
        assert!(nl + nr > 2.0 * (fl + fr), "near is louder");
        assert!(nlp > flp, "far is more muffled");
        assert!((nl - nr).abs() < 1e-4, "dead ahead is centred");
        let (rl, rr, _) = spatial(&l, Vec3::new(0.0, 10.0, 0.0), 1.0, 5.0, 100.0).unwrap();
        assert!(rr > rl * 3.0, "source on the right (+y) is in the right ear: {rl} {rr}");
        let (ll, lr, _) = spatial(&l, Vec3::new(0.0, -10.0, 0.0), 1.0, 5.0, 100.0).unwrap();
        assert!(ll > lr * 3.0, "source on the left is in the left ear");
        assert!(spatial(&l, Vec3::new(150.0, 0.0, 0.0), 1.0, 5.0, 100.0).is_none(), "out of earshot");
        // turning around swaps the sides
        let back = Listener { yaw: PI, ..l };
        let (bl, br, _) = spatial(&back, Vec3::new(0.0, 10.0, 0.0), 1.0, 5.0, 100.0).unwrap();
        assert!(bl > br * 3.0);
    }

    #[test]
    fn mixer_plays_a_one_shot_to_completion_and_frees_the_voice() {
        let mut m = Mixer::new(bank(), 48_000);
        m.apply(Cmd::Play { sound: Sound::HitMarker, gl: 0.8, gr: 0.8, pitch: 1.0, lp: 1.0 });
        assert_eq!(m.active_voices(), 1);
        let mut out = vec![0.0; 2 * 512];
        m.render(&mut out);
        assert!(peak(&out) > 0.05, "audible");
        for _ in 0..20 {
            m.render(&mut out);
        }
        assert_eq!(m.active_voices(), 0, "finished voices are released");
        m.render(&mut out);
        assert_eq!(peak(&out), 0.0, "silence afterwards");
    }

    #[test]
    fn mixer_pans_and_never_clips() {
        let mut m = Mixer::new(bank(), 44_100);
        m.apply(Cmd::Play { sound: Sound::ShotPulse, gl: 0.0, gr: 1.0, pitch: 1.0, lp: 1.0 });
        let mut out = vec![0.0; 2 * 1024];
        m.render(&mut out);
        let (l, r): (f32, f32) = out.chunks(2).fold((0.0, 0.0), |a, f| (a.0 + f[0].abs(), a.1 + f[1].abs()));
        assert!(l == 0.0 && r > 1.0, "hard right: {l} {r}");
        // 200 explosions at once must stay inside +-1 thanks to the limiter, and the voice cap holds
        let mut m = Mixer::new(bank(), 44_100);
        for _ in 0..200 {
            m.apply(Cmd::Play { sound: Sound::ExplosionBig, gl: 1.0, gr: 1.0, pitch: 1.0, lp: 1.0 });
        }
        assert!(m.active_voices() <= MAX_VOICES);
        m.render(&mut out);
        assert!(peak(&out) <= 1.0);
    }

    #[test]
    fn quiet_sounds_do_not_steal_voices_from_loud_ones_but_loud_ones_do() {
        let mut m = Mixer::new(bank(), 44_100);
        for _ in 0..MAX_VOICES {
            m.apply(Cmd::Play { sound: Sound::ExplosionBig, gl: 0.5, gr: 0.5, pitch: 1.0, lp: 1.0 });
        }
        m.apply(Cmd::Play { sound: Sound::HitMarker, gl: 0.01, gr: 0.01, pitch: 1.0, lp: 1.0 });
        assert!(m.voices.iter().all(|v| v.tgl >= 0.5), "a whisper must not evict an explosion");
        m.apply(Cmd::Play { sound: Sound::ShotPulse, gl: 0.9, gr: 0.9, pitch: 1.0, lp: 1.0 });
        assert!(m.voices.iter().any(|v| v.tgl >= 0.9), "a louder sound takes a quiet voice");
    }

    #[test]
    fn pitch_changes_playback_speed() {
        let mut slow = Mixer::new(bank(), 44_100);
        let mut fast = Mixer::new(bank(), 44_100);
        slow.apply(Cmd::Play { sound: Sound::Explosion, gl: 1.0, gr: 1.0, pitch: 0.5, lp: 1.0 });
        fast.apply(Cmd::Play { sound: Sound::Explosion, gl: 1.0, gr: 1.0, pitch: 2.0, lp: 1.0 });
        let mut out = vec![0.0; 2 * 44_100];
        slow.render(&mut out);
        fast.render(&mut out);
        assert_eq!(fast.active_voices(), 0, "double speed finishes inside a second");
        assert_eq!(slow.active_voices(), 1, "half speed does not");
    }

    #[test]
    fn loops_play_until_not_refreshed_then_fade_out() {
        let mut m = Mixer::new(bank(), 44_100);
        let cmd = Cmd::Loop { key: 7, sound: Sound::TankEngine, gl: 0.5, gr: 0.5, pitch: 1.0, lp: 1.0 };
        let mut out = vec![0.0; 2 * 2205]; // 50 ms blocks
        for _ in 0..40 {
            m.apply(cmd.clone()); // refreshed every block
            m.render(&mut out);
        }
        assert_eq!(m.active_voices(), 1, "kept alive by refreshes (never doubled)");
        assert!(peak(&out) > 0.05);
        for _ in 0..60 {
            m.render(&mut out); // 3 s with no refresh
        }
        assert_eq!(m.active_voices(), 0, "stale loop is removed");
        assert!(peak(&out) < 1e-3);
    }

    #[test]
    fn wav_files_are_well_formed() {
        let dir = std::env::temp_dir().join("holofront_wav_test.wav");
        write_wav(&dir, &[0.0, 0.5, -0.5, 1.0], 44_100).unwrap();
        let bytes = std::fs::read(&dir).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 44_100);
        assert_eq!(bytes.len(), 44 + 8);
        let _ = std::fs::remove_file(&dir);
    }
}
