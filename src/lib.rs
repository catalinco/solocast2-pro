//! Lighting and volume control for the HyperX SoloCast 2 Pro microphone.

pub mod audio;
pub mod config;
pub mod device;
pub mod effects;
pub mod engine;
#[cfg(feature = "gui")]
pub mod gui;
