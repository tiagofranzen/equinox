//! Stand-ins for the Windows-only modules. Equalizer APO setup, the Windows
//! "Audio enhancements" pack, microphone tools and WASAPI don't exist on Linux,
//! where Easy Effects does the processing. Each function reports "not available".

const NA: &str = "not available on Linux";

pub mod apo_setup {
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum Mode {
        LfxGfx,
        SfxMfx,
        SfxEfx,
    }

    impl Mode {
        pub fn label(self) -> &'static str {
            match self {
                Mode::LfxGfx => "LFX/GFX",
                Mode::SfxMfx => "SFX/MFX",
                Mode::SfxEfx => "SFX/EFX",
            }
        }
    }

    #[derive(Clone, Debug, Default, Serialize, Deserialize)]
    pub struct DeviceResult {
        pub guid: String,
        pub installed: bool,
        pub verified: Option<bool>,
        pub mode: Option<Mode>,
        pub message: String,
        #[serde(default)]
        pub note: String,
    }

    #[derive(Clone, Debug, Default, Serialize, Deserialize)]
    pub struct Report {
        pub devices: Vec<DeviceResult>,
        pub error: Option<String>,
        pub reboot_suggested: bool,
        pub pack_error: Option<String>,
        pub pack_ready: bool,
    }

    impl Report {
        pub fn installed_any(&self, _requested: &[String]) -> bool {
            false
        }
    }

    #[derive(Debug)]
    pub enum SetupError {
        Cancelled,
        Failed(String),
    }

    impl std::fmt::Display for SetupError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(match self {
                Self::Cancelled => "Device setup cancelled. No changes were made.",
                Self::Failed(message) => message,
            })
        }
    }

    pub fn setup(_install: &[String], _uninstall: &[String], _pack: bool) -> Report {
        Report {
            error: Some(super::NA.into()),
            ..Default::default()
        }
    }

    pub fn loaded_stages(_guid: &str, _input: bool) -> (bool, bool) {
        (false, false)
    }

    pub fn download_equalizer_apo() -> Result<std::path::PathBuf, String> {
        Err(super::NA.into())
    }

    pub fn elevated_main(_args: &[String]) {}

    pub fn run_elevated(_install: &[String], _uninstall: &[String], _installer: Option<&std::path::Path>) -> Result<Report, SetupError> {
        Err(SetupError::Failed(super::NA.into()))
    }

    pub fn run_elevated_pack(_mics: &[String]) -> Result<Report, SetupError> {
        Err(SetupError::Failed(super::NA.into()))
    }
}

pub mod enhance {
    pub fn effect_pack(_guid: &str, _capture: bool) -> Option<String> {
        None
    }
    pub fn selected(_guid: &str, _capture: bool) -> Option<String> {
        None
    }
    pub fn equinox_selected(_guid: &str, _capture: bool) -> bool {
        true
    }
    pub fn overridden(_guid: &str, _capture: bool) -> bool {
        false
    }
    pub fn pack_name(_guid: &str, _capture: bool) -> &'static str {
        "Easy Effects"
    }
    pub fn use_device_effects(_guid: &str, _capture: bool) -> Result<(), String> {
        Err(super::NA.into())
    }
    pub fn use_equinox(_guid: &str, _capture: bool) -> Result<(), String> {
        Err(super::NA.into())
    }
    pub fn use_best(_guid: &str, _capture: bool) -> Result<bool, String> {
        Err(super::NA.into())
    }
    pub fn reload(_guid: &str, _capture: bool) -> Result<(), String> {
        Err(super::NA.into())
    }
    pub fn fix(_guid: &str, _capture: bool) -> Result<bool, String> {
        Err(super::NA.into())
    }
}

pub mod effectpack {
    pub const PACK: &str = "";
    pub const BASE_NAME: &str = "Equinox";
    pub fn supported() -> bool {
        false
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Status {
        Installed,
        Missing,
        Unsupported(String),
    }

    pub fn status() -> Status {
        Status::Unsupported(super::NA.into())
    }
    pub fn installed() -> bool {
        false
    }
    pub fn install() -> Result<(), String> {
        Err(super::NA.into())
    }
    pub fn display_name(eq: Option<&str>) -> String {
        eq.map_or_else(|| BASE_NAME.to_string(), |e| format!("{BASE_NAME}: {e}"))
    }
    pub fn set_name(_name: &str) -> Result<bool, String> {
        Ok(false)
    }
    pub fn eq_name(_state: &crate::model::State, _chain: &crate::model::Chain) -> Option<String> {
        None
    }
    pub fn sync_name(_state: &crate::model::State) {}
}

pub mod miccheck {
    pub const BANDS: [f32; 8] = [63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0];

    #[derive(Clone, Debug)]
    pub struct Check {
        pub bands: Vec<(f32, f32, f32)>,
        pub measured: f32,
        pub expected: f32,
        pub error: f32,
    }

    impl Check {
        pub fn applied(&self) -> Option<bool> {
            None
        }
    }

    pub fn run_for(_state: &crate::model::State, _mic: &str, _seconds: f32) -> Result<Check, String> {
        Err(super::NA.into())
    }

    pub fn run(_mic: &str, _seconds: f32, _expected: impl Fn(f32) -> f32) -> Result<Check, String> {
        Err(super::NA.into())
    }
}

pub mod monitor {
    pub struct Monitor {
        mic: String,
    }

    impl Monitor {
        pub fn start(mic: &str, _volume: f32) -> Monitor {
            Monitor { mic: mic.to_string() }
        }
        pub fn mic(&self) -> &str {
            &self.mic
        }
        pub fn set_volume(&self, _volume: f32) {}
        pub fn error(&self) -> Option<String> {
            Some(super::NA.into())
        }
        pub fn running(&self) -> bool {
            false
        }
        pub fn frames(&self) -> u32 {
            0
        }
        pub fn take_peak(&self) -> f32 {
            0.0
        }
    }
}

pub mod wasapi {}
