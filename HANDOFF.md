# Holofront — Agent Handoff

**Date:** 2026-11-30  
**State:** Lib + integration tests green. Viewer (`play`) builds with `--features viewer`. Realtime audio is wired under `--features full` / `audio` (needs system ALSA / `libasound` to *link*; gracefully disables at runtime if no output device).

---

## What this project is

Deterministic, class-based **Conquest** shooter simulation (`hecs` ECS) with:

- Two maps: `dune` and large `basin` (up to 256 players via `--players`)
- 9 classes (4 basics + 2 faction specials + Force **Knight**)
- Optional software-rendered 3D viewer (`play`) and headless `sim` / `shot` / `sound` bins
- Procedural audio (`src/audio.rs`) + optional `cpal` backend

---

## Build / run

```bash
# Always: unit + integration tests (no system audio libs required)
cargo test --release --lib
cargo test --release --test abilities --test match_rules --test world3d

# Headless match
cargo run --release --bin sim -- --map basin --players 64

# Viewer (no audio)
cargo run --release --features viewer --bin play -- --map basin --players 64

# Viewer + audio (needs ALSA / equivalent for cpal)
cargo run --release --features full --bin play -- --map basin --players 64
```

**Tuning file (preferred):**

```bash
cargo run --release --bin sim -- --write-tuning tuning.txt --list-tuning
# edit tuning.txt, then:
cargo run --release --features viewer --bin play -- --tuning tuning.txt
# or leave tuning.txt in cwd (auto-loaded)
# CLI overrides: --set key=value
```

Features (`Cargo.toml`): `viewer` (winit/softbuffer), `audio` (cpal), `full` = both.

---

## Architecture (short)

| Area | Path | Notes |
|------|------|--------|
| Sim step | `src/game.rs` | Fixed `DT = 1/60`. Systems: ai → respawn → pads → interact → control → vehicles → movement → projectiles → mines → conquest → rules |
| Components | `src/components.rs` | `Input` is the single control interface for human + bots |
| Classes | `src/classes.rs` | Static tables; **runtime** health/speed/unlock/damage use `Tuning` |
| Tuning | `src/tuning.rs` | All gameplay knobs; load/save `key=value` files |
| CLI | `src/cli.rs` | Shared flags + `--tuning` / `--write-tuning` / `--set` / `--list-tuning` |
| AI | `src/ai.rs` | Flow fields, goals, combat; movement is smoothed; rolls are rare |
| Viewer | `src/bin/play.rs` | Input, camera, HUD, effects; optional audio director |
| Audio | `src/audio.rs` | Bank / Mixer / Director / `backend::AudioOut` (`feature = "audio"`) |
| HUD | `src/hud3d.rs` | Feed, radar, friend markers, class prompts |

Events: `Event` in `game.rs` (Kill, Damage, Sfx, ForceReady, ClassChanged, posts, match end, …). Viewer and Director consume them.

---

## Recent design decisions (important)

### Force (Knight)
- Unlock: **force points** (not match points). Default **15** (`knight_unlock`).
- Earn force points from: kills (`force_kill_points=5`), **assists** (`force_assist_points=3`, window `assist_window`), captures (`force_capture_points=3`).
- Dying **as** Knight resets force points to 0.
- On crossing unlock: `Event::ForceReady` → HUD prompt → **Y / Enter** calls `Game::accept_force_class` (queue Knight, instant respawn at nearest owned post).
- **Bug fixed:** `force_offer` must *not* be cleared every sim step (was wiping the prompt).
- Primary ability is **Force Pull** (not push): yanks units/projectiles toward caster.
- Sword damage tuned for ~**2 hits** to kill a 100 HP soldier (`sword_damage=100` × `damage_scale=0.5`).
- **Block (MMB hold):** 100% frontal bolt deflect; also blocks enemy Force pulls and Force sword hits from the front.
- Mid-swing also strengthens deflect.

### Class change
- Keys **1–7** queue `Loadout.next`.
- **Enter / E** at an **owned post**: `try_class_swap_at_base` applies class immediately (full heal/ammo).
- Near a vehicle, interact boards first.

### Vehicles
- Board if tank is **empty** or driven only by an **allied bot** (bot is ejected).
- Cannot take from a human player or an enemy driver.
- Empty enemy tanks still hijackable (`try_board(..., own_team_only=false)`).

### Scout sensor
- **Self-only vision.** `Status.spotted` + `Status.spotted_by: Option<Entity>`.
- HUD wall-hacks and radar dots only if `spotted_by == local player`.
- Not shared with teammates.

### Bots
- Longer goal timers, longer strafe holds, smoothed `move_dir`, reduced ability spam.
- **Rolls are rare** (only near-death / occasional threat); do not reintroduce high roll chances.

### Audio
- Wired in `play` under `feature = "audio"`: `AudioOut::start()`, `Director` on each event frame + `update` for loops/footsteps.
- If device open fails, logs and continues muted.
- This sandbox often lacks ALSA headers (`alsa-sys`); code compiles with `viewer` alone. On a desktop with `libasound2-dev`, `full` should link.

---

## Controls (`play`)

| Input | Action |
|-------|--------|
| WASD | Move / drive |
| Mouse | Look (captured) |
| LMB | Fire |
| RMB | Class ability |
| MMB | Knight: hold block; others: zoom toggle |
| F | Roll |
| R | Reload (or restart when match over) |
| G | Ability 2 (Force Leap) |
| E / Enter | Board vehicle **or** class swap at owned base |
| 1–7 | Queue class |
| Y / Enter | Accept Force unlock when prompted |
| Z/X | Cycle preferred spawn post |
| V | Third person |
| Esc | Pause / ungrab |

---

## Tuning

- Source of truth: `src/tuning.rs` (`Tuning` on `Config`).
- File format: `key=value`, `#` comments (same as `--list-tuning`).
- Auto-load `./tuning.txt` if present.
- Order: defaults → file → `--set`.
- Do **not** re-hardcode combat numbers in systems; read `self.config.tuning`.

Notable keys: `damage_scale`, `knight_*`, `force_*`, `sword_*`, `move_accel`, `mouse_sens_base`, `zoom_*`, class health/speed/damage mults, vehicle knobs.

---

## Known gaps / good next work

1. **Audio on CI/sandbox:** document or feature-gate more cleanly; optional stub backend without ALSA.
2. **ForceReady for captures** already emits; confirm HUD only for human player (yes).
3. **Bot Force Pull usage** — AI still triggers pull in crowds; verify feel.
4. **Respawn unlock** uses `tuning.class_unlock`; static `unlocked()` in `classes.rs` still used in some tests — keep in sync with `knight_unlock` default.
5. **play warnings:** unused `mouse` field (harmless).
6. **Networked multiplayer:** none; single local player + bots only.
7. **Balance pass** after Force damage / pull change (Soldier TTK, Knight vs tanks).
8. **Sensor UX:** optional world ping only the scout hears (audio already local via spatial).

---

## Test status (last run)

- `cargo test --release --lib` — **57 passed**
- `cargo test --release --test abilities` — **27 passed**
- `match_rules` / `world3d` — previously green after Force/boarding changes; re-run after large edits
- `cargo check --features viewer --bin play` — **ok**
- `cargo check --features full --bin play` — may fail without system ALSA

---

## Files most often touched

- `src/game.rs` — rules, combat, interact, force, boarding
- `src/tuning.rs` / `tuning.txt` — balance
- `src/bin/play.rs` — input, force offer, audio hookup
- `src/ai.rs` — bot feel
- `src/components.rs` — `Status` / `Score` / `Input`
- `src/classes.rs` — ability enum / weapon tables
- `src/audio.rs` — procedural SFX + backend
- `src/hud3d.rs` — radar / markers / prompts

---

## Agent checklist for the next change

1. Prefer `--set` / `tuning.txt` over new magic numbers.
2. Keep sim deterministic for a given `Config::seed` (no wall clock in `Game::step`).
3. Rising-edge actions (roll, reload, abilities, interact, force accept) go through `Pending` or equivalent and survive until a step runs.
4. After API changes to `Event` / `Ability` / `Sfx`, update `sim` match arms, tests, HUD labels, and AI matches.
5. Run `abilities` + `world3d` if you touch combat, vehicles, or Force.
6. Do not clear `force_offer` except on accept, match reset, or explicit dismiss.
