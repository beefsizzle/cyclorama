//! `cyclorama`: ultra-lightweight 8-bit color-cycling animated wallpaper engine.
//!
//! Designed with zero Wayland/GUI dependencies in the core crate (`default-features = false`)
//! so it can be embedded directly into a Rust desktop shell (such as Daru), or built with
//! the `wayland` + `cli` + `bake` features as a standalone Wayland wallpaper runner.

#[cfg(feature = "wayland")]
pub mod control;
pub mod cycle;
pub mod demo;
pub mod error;
pub mod formats;
pub mod render;
pub mod scene;
pub mod state;

#[cfg(feature = "bake")]
pub mod bake;

#[cfg(feature = "wayland")]
pub mod wayland;

pub use cycle::PaletteStepper;
pub use error::{Error, Result};
pub use render::{compute_viewport_transform, DamageRect, DirtyRenderer, ViewportTransform};
pub use scene::{ColorCycle, CycleMode, Overrides, ScaleMode, Scene, SceneConfig};
pub use state::Wallpaper;
