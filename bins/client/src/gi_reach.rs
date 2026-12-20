//! The `--gi-reach` flag (#406): Primary's bounce reach for the game, the bench and look-dev.
//!
//! The names are the three tiers (`floor`, `mid`, `ceiling`); a number is metres (or with `m`/`km`)
//! or Voxels with `v`/`voxels`. A pinned reach is what the report's `machine.gi_reach` records.

use render::GiReach;

/// What the flag takes, for the usage lines and the errors.
pub(crate) const VALUE_HELP: &str = "floor|mid|ceiling|<metres>[m]|<kilometres>km|<voxels>v|voxels";

/// Parses `--gi-reach`'s value into a [`GiReach`].
pub(crate) fn parse(text: &str) -> Result<GiReach, String> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    match lower.as_str() {
        "floor" => return Ok(GiReach::FLOOR),
        "mid" => return Ok(GiReach::MID),
        "ceiling" => return Ok(GiReach::CEILING),
        _ => {}
    }
    let (number, scale) = if let Some(n) = lower.strip_suffix("km") {
        (n, 1000.0 * brick_store::VOXELS_PER_METRE)
    } else if let Some(n) = lower.strip_suffix("voxels") {
        (n, 1.0)
    } else if let Some(n) = lower.strip_suffix('v') {
        (n, 1.0)
    } else if let Some(n) = lower.strip_suffix('m') {
        (n, brick_store::VOXELS_PER_METRE)
    } else {
        (lower.as_str(), brick_store::VOXELS_PER_METRE)
    };
    let value: f64 = number
        .trim()
        .parse()
        .map_err(|_| format!("--gi-reach takes {VALUE_HELP}, not {text:?}"))?;
    let voxels = value * scale;
    if !voxels.is_finite() || voxels < 1.0 || voxels > f64::from(u32::MAX) {
        return Err(format!(
            "--gi-reach must be positive and fit in Voxels, not {text:?}"
        ));
    }
    Ok(GiReach {
        voxels: voxels.round() as u32,
    })
}

/// Takes `--gi-reach VALUE` or `--gi-reach=VALUE` out of `args`, wherever it is, and returns the
/// rest and the reach if it was given.
pub(crate) fn take(args: Vec<String>) -> Result<(Vec<String>, Option<GiReach>), String> {
    let mut rest = Vec::with_capacity(args.len());
    let mut reach = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--gi-reach" {
            let value = args
                .next()
                .ok_or_else(|| format!("--gi-reach needs {VALUE_HELP}"))?;
            reach = Some(parse(&value)?);
        } else if let Some(value) = arg.strip_prefix("--gi-reach=") {
            reach = Some(parse(value)?);
        } else {
            rest.push(arg);
        }
    }
    Ok((rest, reach))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_takes_the_tiers_metres_kilometres_and_voxels() {
        assert_eq!(parse("floor").unwrap(), GiReach::FLOOR);
        assert_eq!(parse("mid").unwrap(), GiReach::MID);
        assert_eq!(parse("ceiling").unwrap(), GiReach::CEILING);
        assert_eq!(parse("3300").unwrap().voxels, 66_000);
        assert_eq!(parse("3300m").unwrap().voxels, 66_000);
        assert_eq!(parse("3.3km").unwrap().voxels, 66_000);
        assert_eq!(parse("16384v").unwrap().voxels, 16_384);
        assert_eq!(parse("65536voxels").unwrap().voxels, 65_536);
        for bad in ["", "fast", "0", "-1", "nan", "999999999999"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn take_removes_the_flag_wherever_it_is_and_keeps_the_rest_in_order() {
        let (rest, reach) = take(
            ["bench", "--out", "o", "--gi-reach", "ceiling", "--short"]
                .map(String::from)
                .to_vec(),
        )
        .unwrap();
        assert_eq!(rest, ["bench", "--out", "o", "--short"]);
        assert_eq!(reach, Some(GiReach::CEILING));
        let (rest, reach) =
            take(["--gi-reach=820m", "lookdev"].map(String::from).to_vec()).unwrap();
        assert_eq!(rest, ["lookdev"]);
        assert_eq!(reach.unwrap().voxels, 16_400);
        assert!(take(["--gi-reach"].map(String::from).to_vec()).is_err());
    }
}
