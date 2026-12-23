//! Daedalus AI: small language models that run on the user's computer and nowhere
//! else, with llama.cpp's server. The AI Assistant window answers questions about the
//! code; Write Comment and code offered for a comment work in the editor. The models
//! keep their own names (Qwen2.5-Coder-1.5B-Instruct and others): each is downloaded
//! once, on request, or taken from a file already on the computer, and held by one
//! helper program for every window while it is used.
//!
//! An edition that wants it lists [`DaedalusAi`] among its plugins, calls
//! [`helper::main`] first thing in its `main`, and ships llama.cpp's server in
//! `lib/llama` of its package.

mod assistant;
pub mod client;
pub mod helper;
pub mod model;
mod plugin;
pub mod server;
pub mod task;

pub use plugin::DaedalusAi;
