//! Classic retro color-cycling format loaders (Deluxe Paint IFF/ILBM/PBM & CanvasCycle JSON).

pub mod canvascycle;
pub mod ilbm;

pub use canvascycle::{load_canvascycle, parse_canvascycle};
pub use ilbm::{load_ilbm, parse_ilbm};
