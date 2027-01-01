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
    /// #790: bushes and the grass's tint go on past the last level with ground cover.
    pub cover: bool,
    /// #790: how wood that is drawn wider than it is gets its colour.
    pub trunks: Trunks,
}

/// What a far Voxel of wood takes in place of its bark, by how much wider than the wood it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Trunks {
    /// Nothing: today's bark.
    #[default]
    Bark,
    /// Dark wood, like the shade between far trunks.
    Dark,
    /// The tree's own leaves.
    Leaf,
}

impl FarBricks {
    /// What `value`, the variable's, asks for. `None` is an unset variable.
    pub fn parse(value: Option<&str>) -> Result<Self, String> {
        let (value, trunks) = match value {
            Some("cover,trunk-dark") => (Some("cover"), Trunks::Dark),
            Some("cover,trunk-leaf") => (Some("cover"), Trunks::Leaf),
            value => (value, Trunks::Bark),
        };
        let (mix, canopy, cover) = match value {
            None | Some("") => (false, false, false),
            Some("mix") => (true, false, false),
            Some("canopy") => (false, true, false),
            Some("mix,canopy") => (true, true, false),
            Some("cover") => (false, false, true),
            Some("canopy,cover") => (false, true, true),
            Some(other) => {
                return Err(format!(
                    "{VARIABLE} is {other:?}: it must be unset, \"\", \"mix\", \"canopy\", \
                     \"mix,canopy\", \"cover\", \"canopy,cover\", \"cover,trunk-dark\" or \
                     \"cover,trunk-leaf\""
                ));
            }
        };
        Ok(Self {
            mix,
            canopy,
            cover,
            trunks,
        })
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
                        "far bricks ({VARIABLE}): mix {}, canopy {}, cover {}, trunks {:?}",
                        far.mix, far.canopy, far.cover, far.trunks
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
    fn only_the_known_choices_are_taken() {
        let far = |mix, canopy| {
            Ok(FarBricks {
                mix,
                canopy,
                cover: false,
                trunks: Trunks::Bark,
            })
        };
        let cover = |canopy| {
            Ok(FarBricks {
                mix: false,
                canopy,
                cover: true,
                trunks: Trunks::Bark,
            })
        };
        for (value, trunks) in [
            ("cover,trunk-dark", Trunks::Dark),
            ("cover,trunk-leaf", Trunks::Leaf),
        ] {
            let want = cover(false).map(|far: FarBricks| FarBricks { trunks, ..far });
            assert_eq!(FarBricks::parse(Some(value)), want);
        }
        assert_eq!(FarBricks::parse(Some("cover")), cover(false));
        assert_eq!(FarBricks::parse(Some("canopy,cover")), cover(true));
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
