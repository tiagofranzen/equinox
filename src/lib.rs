//! equinox: a system-wide equalizer for Windows, driving Equalizer APO.
//! Shared by the app (`equinox.exe`) and the command line (`eqx.exe`).

pub mod analyzer;
pub mod apo;
#[cfg(windows)]
pub mod apo_setup;
pub mod autoeq;
pub mod devices;
pub mod dsp;
#[cfg(windows)]
pub mod effectpack;
pub mod engine;
#[cfg(windows)]
pub mod enhance;
#[cfg(not(windows))]
pub mod easyeffects;
#[cfg(not(windows))]
pub mod proc;
pub mod eqtext;
pub mod fetch;
pub mod icon;
#[cfg(windows)]
pub mod miccheck;
pub mod miclib;
pub mod model;
#[cfg(windows)]
pub mod monitor;
pub mod paths;
pub mod presets;
pub mod scope;
pub mod store;
#[cfg_attr(not(windows), path = "sys_linux.rs")]
pub mod sys;
pub mod update;
#[cfg(windows)]
pub mod wasapi;

// Windows-only features have no Linux counterpart; these stand-ins keep the
// shared GUI and CLI compiling and report "not available".
#[cfg(not(windows))]
mod stubs;
#[cfg(not(windows))]
pub use stubs::{apo_setup, effectpack, enhance, miccheck, monitor, wasapi};
