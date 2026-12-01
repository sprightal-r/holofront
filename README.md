> **OUTDATED - describes the previous milestone. See HANDOFF.md for current state.**

# holofront

A class-based **3D Conquest battle game** in Rust, in the spirit of the 2005 Battlefront II:
first- and third-person infantry combat, drivable hover tanks, command-post capture, class
unlocks and AI bots, on a rolling-dune arena. Everything is original content (see
[Departures](#deliberate-departures-from-the-report)), and the whole game - simulation **and**
3D renderer - is plain Rust with no GPU and no asset files.

![first person](docs/first_person.png)

| | |
|---|---|
| ![third person](docs/third_person.png) | ![tank combat](docs/tank_combat.png) |
| ![driving](docs/driving.png) | ![overview](docs/overview.png) |

## Run it

```bash
cargo run --release --features viewer --bin play                 # play: you + 11 bots vs 12 bots
cargo run --release --features viewer --bin play -- --spectate   # free-fly camera over a bot match
cargo run --release --bin sim -- --seed 7 --events               # headless match + statistics
cargo run --release --bin shot -- --time 90 --cam first --out shot.png   # headless 3D screenshot
cargo test --release                                             # 75 tests
```

Needs Rust 1.75+. On Linux the window uses X11 (also fine under XWayland); the library, `sim`,
`shot` and the tests need no system packages at all.

**Controls:** WASD move (drive, in a tank) - mouse look (captured) - LMB fire - RMB class ability -
Space jump - E enter/leave a hover tank - V first/third person - 1-6 class for next spawn -
Z/X spawn point while down - Esc release mouse (Esc again quits) - R new match.
Options: `--res 1920x1080`, `--scale 2` (render at half resolution), `--fov`, `--sens`,
`--bots N`, `--no-vehicles`, `--seed`. Mouse capture is lost on focus loss; click to resume.

## What's in the game

**3D world.** Rolling dunes (point-symmetric, so neither base has the high ground), flat command-post
platforms, three obstacle heights - tall walls (6 m), mid walls (3 m) and 1 m crates you can shoot
over and jump onto. Units follow the terrain, jump (~1 m), and hop onto crates. Bolts travel in 3D:
terrain, walls and crates stop them at their real height; headshots do 1.5x.

**Vehicles.** Each owned command post has a pad that builds a hover tank for its owner (12 s).
Enter/leave with E (an empty enemy tank can be hijacked). The driver steers with WASD and aims
the turret cannon with the mouse; riders can't capture or be shot, and die with the tank. Rockets and
cannon shells hurt armor; rifles barely scratch it. Wrecks smoke and are rebuilt after 35 s.
Bots board friendly tanks when they spawn and drive them to posts along a wide-clearance flow
field, hunting enemy tanks and infantry with the turret. Heavies actively hunt armor.

**Conquest.** Capture rate scales with net units in the zone, neutralise-then-capture, spawn only at
owned posts, a ticket per death, ticket bleed for holding a majority, domination win, time limit.
Four basic + two special classes per faction (Concord: Marshal, Vaulter; Syndicate: Warden,
Stalker), unlocked by match points, with mines / dash / shield / cloak abilities.

**Bots.** Flow-field navigation, 3D line-of-sight targeting, post assignment (crowding / threat /
stickiness), strafing, jumping, reaction delay, burst fire, per-bot skill, tank driving. They use
exactly the same `Input` component as the human.

**HUD.** Tickets and timer, command-post markers with distance and capture progress, rotating radar
showing walls and units, friendly markers, crosshair that turns red over an enemy, hit markers,
damage-direction arcs, health / class / rank / ability cooldown, tank health and cannon reload,
"E - enter hover tank" prompts, kill feed, respawn screen with class and spawn-point choice.

## How the renderer works

`gfx.rs` is a small software rasterizer: scanline triangles with a 1/z depth buffer, near-plane
clipping, back-face culling, flat shading from a sun + hemisphere light, distance fog, a gradient
sky, depth-tested 3D lines (bolts) and alpha-blended billboard discs (explosions, glows). `scene.rs`
builds ~21k static triangles once per map (terrain, buildings, crates, post platforms, mountain
skyline) and rebuilds low-poly infantry (a distinct silhouette per class), tanks and effects every
frame. It reads the ECS world and nothing else, so a GPU renderer can replace it without touching
`game` or `ai`.

Measured on one CPU core: **4-7 ms per frame at 960x540, 11 ms at 1920x1080** (~21k static + a few
thousand dynamic triangles), so it holds 60 fps with headroom.

## Layout

```
src/game.rs    3D simulation: physics, projectiles, vehicles, Conquest rules   src/ai.rs  bot brains
src/map.rs     tile map, terrain heightfield, height-aware collision, 3D rays, flow fields
src/gfx.rs     software rasterizer          src/scene.rs   world + models + effects
src/hud3d.rs   3D HUD                        src/render.rs  2D renderer (sim PNG frames, HUD font)
src/bin/play.rs   winit window, mouse look   src/bin/sim.rs  headless runner   src/bin/shot.rs  screenshots
tests/            match_rules.rs (rules)  world3d.rs (3D + vehicles)  render3d.rs (renderer)
```

## Balance snapshot (60 seeded 12v12 matches, vehicles on)

Avg match 9.9 min (9.0-10.7), Concord/Syndicate wins 33/27, ~70 deaths/min, ~32 tanks destroyed
per match, ~2% of bot-samples flagged stuck. Class K/D 0.71 (Engineer) to 1.32 (Marshal). The sim
prints a per-class table; tuning knobs live in `game.rs` (`DAMAGE_SCALE`, `CAPTURE_RATE`,
`BLEED_RATE`, ...) and `classes.rs`.

## Deliberate departures from the report

* **Original content.** Factions, classes, weapons, vehicles and the map are invented, and all art is
  primitive low-poly shapes. The report requires replacing proprietary assets/IP, so nothing here
  is taken from the original game.
* **Software renderer instead of wgpu/Bevy.** The build environment had Rust 1.75 and no GPU, which
  ruled both out; a software renderer could also be tested end to end here (screenshots, pixel tests).
* **2.5D simulation.** Units move on a 2D tile grid with height; walls are tile-aligned.

## Not implemented

Starfighters and space maps, heroes, walkers, Hunt / CTF / Hero Assault modes, Galactic Conquest, the
campaign, networking, audio, ammo and reloading, textures, shadows, ragdolls and skeletal animation
(infantry swing their legs; that's it), and more maps.

## Verification notes

* 75 tests (unit + integration). The rules and 3D/vehicle tests were checked by **mutation**:
  deliberately breaking ~16 behaviors (shield, wall/crate collision, jump height, headshot bonus,
  ticket loss, capture rate, tank-driver death, rifle-vs-armor, ...) each makes a specific test fail.
  Two weak tests were found and fixed this way.
* The viewer was run under Xvfb with scripted input (`play --selftest 400`, `--board-tank`), covering
  window creation, the input path, both cameras, boarding and driving a tank, and screenshots.
  **Real mouse capture and keyboard handling are untested by a human**, and Windows/macOS builds
  were not tried here (winit/softbuffer support them).
