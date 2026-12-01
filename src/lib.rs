//! holofront: a class-based Conquest battle simulation.
//!
//! * `game`   - deterministic ECS simulation (hecs) with Conquest rules
//! * `ai`     - bot brains (flow-field navigation, targeting, abilities)
//! * `map`    - data-driven tile maps, collision, line of sight, flow fields
//! * `render` - software 2D renderer (framebuffer) shared by the window and PNG output
//! * `png`    - dependency-free PNG writer

pub mod ai;
pub mod audio;
pub mod classes;
pub mod cli;
pub mod components;
pub mod gfx;
pub mod hud3d;
pub mod game;
pub mod map;
pub mod math;
pub mod png;
pub mod render;
pub mod scene;
pub mod tuning;
pub mod rng;

pub use game::{Config, Event, Game, Outcome};
pub use tuning::Tuning;
