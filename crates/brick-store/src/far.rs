//! Throwaway (#791, #793, the far-view prototype): which trial of how far bricks are made is on,
//! from [`VARIABLE`], read once. Unset is today's bricks, bit for bit.

use std::sync::OnceLock;

/// The environment variable that picks the far bricks.
pub const VARIABLE: &str = "BHAYANAK_FAR_BRICKS";

/// The trials that are on. The default is neither: today's bricks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FarBricks {
    /// #791: a coarse Voxel may hold two ground Materials in quarters ([`crate::mix`]).
    pub mix: bool,
    /// #793: the farthest forests are a canopy surface, not single trees.
    pub canopy: bool,
}

impl FarBricks {
    /// What `value`, the variable's, asks for. `None` is an unset variable.
    pub fn parse(value: Option<&str>) -> Result<Self, String> {
        let (mix, canopy) = match value {
            None | Some("") => (false, false),
            Some("mix") => (true, false),
            Some("canopy") => (false, true),
            Some("mix,canopy") => (true, true),
            Some(other) => {
                return Err(format!(
                    "{VARIABLE} is {other:?}: it must be unset, \"\", \"mix\", \"canopy\" or \
                     \"mix,canopy\""
                ));
            }
        };
        Ok(Self { mix, canopy })
    }

    /// The process's choice, read and printed the first time it is asked for. A value that
    /// [`FarBricks::parse`] does not know ends the run, on whichever thread asks first.
    pub fn get() -> Self {
        static CHOICE: OnceLock<FarBricks> = OnceLock::new();
        *CHOICE.get_or_init(|| {
            let value = std::env::var_os(VARIABLE);
            let parsed = match &value {
                None => Self::parse(None),
                Some(v) => v
                    .to_str()
                    .ok_or_else(|| format!("{VARIABLE} is not UTF-8"))
                    .and_then(|v| Self::parse(Some(v))),
            };
            match parsed {
                Ok(far) => {
                    eprintln!(
                        "far bricks ({VARIABLE}): mix {}, canopy {}",
                        far.mix, far.canopy
                    );
                    far
                }
                Err(error) => {
                    eprintln!("{error}");
                    std::process::exit(2);
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_four_choices_are_taken() {
        let far = |mix, canopy| Ok(FarBricks { mix, canopy });
        assert_eq!(FarBricks::parse(None), far(false, false));
        assert_eq!(FarBricks::parse(Some("")), far(false, false));
        assert_eq!(FarBricks::parse(Some("mix")), far(true, false));
        assert_eq!(FarBricks::parse(Some("canopy")), far(false, true));
        assert_eq!(FarBricks::parse(Some("mix,canopy")), far(true, true));
        for bad in ["canopy,mix", "Mix", "mix ", "both", ","] {
            assert!(FarBricks::parse(Some(bad)).is_err(), "{bad:?}");
        }
    }
}
