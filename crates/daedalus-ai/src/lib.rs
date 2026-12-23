//! Daedalus AI: a small model (SmolLM2-360M-Instruct, 8-bit) that runs on the user's
//! computer and nowhere else. It writes one-line comments for code, and code for a
//! comment. The model is downloaded once, on request, and held by one helper program
//! for every window while it is used.
//!
//! An edition that wants it lists [`DaedalusAi`] among its plugins and calls
//! [`helper::main`] first thing in its `main`.

pub mod client;
mod engine;
pub mod helper;
pub mod model;
mod plugin;
pub mod task;

pub use plugin::DaedalusAi;
