//! Kitty graphics protocol encoding and session state.

pub mod encode;
pub mod probe;
pub mod registry;

pub use encode::{SourceRect, delete_all, place, transmit_png};
pub use registry::Registry;
