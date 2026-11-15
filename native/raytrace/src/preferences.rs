//! Explicit host preferences for the native preview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub reduced_motion: bool,
    pub forced_colors: bool,
    pub diagnostics: bool,
}

impl Preferences {
    pub fn from_env() -> Result<Self, String> {
        fn flag(name: &str) -> Result<bool, String> {
            match std::env::var_os(name) {
                None => Ok(false),
                Some(value) if value == "0" => Ok(false),
                Some(value) if value == "1" => Ok(true),
                Some(_) => Err(format!("{name} must be 0 or 1")),
            }
        }
        Ok(Self {
            reduced_motion: flag("PION_NATIVE_REDUCED_MOTION")?,
            forced_colors: flag("PION_NATIVE_FORCED_COLORS")?,
            diagnostics: flag("PION_NATIVE_BACKGROUND_DIAGNOSTICS")?,
        })
    }
}
