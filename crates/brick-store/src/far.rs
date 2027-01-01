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
    /// Grass texture trial A: ground that is only painted with grass takes a darker, the ground's
    /// own or a lighter Material, not the tip's alone.
    pub grass: bool,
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
        // "grass" alone, or ",grass" after any other choice.
        let (value, grass) = match value {
            Some("grass") => (None, true),
            Some(v) => v
                .strip_suffix(",grass")
                .filter(|rest| !rest.is_empty())
                .map_or((Some(v), false), |rest| (Some(rest), true)),
            None => (None, false),
        };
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
                     \"cover,trunk-leaf\", each of them with \",grass\" after it, or \"grass\""
                ));
            }
        };
        Ok(Self {
            mix,
            canopy,
            cover,
            trunks,
            grass,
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
                        "far bricks ({VARIABLE}): mix {}, canopy {}, cover {}, trunks {:?}, grass {}",
                        far.mix, far.canopy, far.cover, far.trunks, far.grass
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
                grass: false,
            })
        };
        let cover = |canopy| {
            Ok(FarBricks {
                mix: false,
                canopy,
                cover: true,
                trunks: Trunks::Bark,
                grass: false,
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
        let grass = |far: Result<FarBricks, String>| far.map(|f| FarBricks { grass: true, ..f });
        assert_eq!(FarBricks::parse(Some("grass")), grass(far(false, false)));
        assert_eq!(FarBricks::parse(Some("cover,grass")), grass(cover(false)));
        assert_eq!(
            FarBricks::parse(Some("cover,trunk-leaf,grass")),
            grass(FarBricks::parse(Some("cover,trunk-leaf")))
        );
        for bad in [
            "canopy,mix",
            ",grass",
            "grass,cover",
            "Mix",
            "mix ",
            "both",
            ",",
        ] {
            assert!(FarBricks::parse(Some(bad)).is_err(), "{bad:?}");
        }
    }
}
