//! The prototype's Materials (#503): the shipped table with the trial bark, wood and leaf colours
//! added from id 100 up. Nothing here goes into `materials.toml` until a pick is made.
//!
//! **The level of the colours.** Each bark is the measured-from-spectra colour of
//! `real-tree-growth-2026-12-23.md` (section 6) times 0.854, which puts that table's mean at the
//! shipped `bark`'s brightness (itself the halfway albedo of `docs/look.md`): the table is used
//! for the ratio between kinds only, as its own note says. Each wood is that document's planed
//! wood times 0.54, which puts the mean at the shipped `wood`.

use std::fmt::Write as _;

use brick_store::Material;
use materials::MaterialTable;

/// Name, linear RGB, value jitter, hue jitter (degrees), transmission.
pub type Row = (&'static str, [f32; 3], f32, f32, f32);

pub const ROWS: &[Row] = &[
    // Birch and beech (smooth).
    ("p birch white", [0.43, 0.40, 0.34], 0.07, 2.0, 0.0),
    ("p birch cream", [0.34, 0.29, 0.22], 0.08, 3.0, 0.0),
    ("p birch black", [0.055, 0.045, 0.036], 0.15, 2.0, 0.0),
    ("p beech grey", [0.222, 0.196, 0.145], 0.07, 3.0, 0.0),
    ("p beech dark", [0.150, 0.132, 0.100], 0.08, 3.0, 0.0),
    ("p lichen", [0.30, 0.32, 0.22], 0.10, 4.0, 0.0),
    // Oak (ridged).
    ("p oak bark", [0.162, 0.128, 0.085], 0.12, 4.0, 0.0),
    ("p oak ridge", [0.208, 0.168, 0.118], 0.10, 3.0, 0.0),
    ("p oak furrow", [0.068, 0.050, 0.032], 0.12, 3.0, 0.0),
    // Pine, spruce, redwood (plated).
    ("p pine plate", [0.205, 0.116, 0.066], 0.12, 4.0, 0.0),
    ("p pine orange", [0.300, 0.137, 0.051], 0.12, 4.0, 0.0),
    ("p pine grey", [0.150, 0.110, 0.080], 0.12, 3.0, 0.0),
    ("p pine groove", [0.062, 0.040, 0.027], 0.12, 3.0, 0.0),
    ("p spruce bark", [0.137, 0.102, 0.060], 0.14, 4.0, 0.0),
    ("p spruce light", [0.190, 0.145, 0.095], 0.12, 4.0, 0.0),
    ("p redwood bark", [0.188, 0.077, 0.034], 0.12, 4.0, 0.0),
    ("p redwood light", [0.260, 0.125, 0.060], 0.12, 4.0, 0.0),
    ("p redwood dark", [0.090, 0.038, 0.019], 0.12, 3.0, 0.0),
    // Peeling: sycamore, eucalyptus, cherry.
    ("p plane cream", [0.34, 0.31, 0.20], 0.08, 4.0, 0.0),
    ("p plane green", [0.19, 0.20, 0.12], 0.10, 5.0, 0.0),
    ("p plane brown", [0.135, 0.103, 0.070], 0.12, 4.0, 0.0),
    ("p gum pale", [0.33, 0.27, 0.19], 0.07, 3.0, 0.0),
    ("p gum strip", [0.165, 0.098, 0.058], 0.14, 4.0, 0.0),
    ("p cherry bark", [0.120, 0.051, 0.034], 0.10, 3.0, 0.0),
    ("p cherry band", [0.215, 0.120, 0.078], 0.10, 3.0, 0.0),
    ("p cherry curl", [0.270, 0.135, 0.060], 0.10, 4.0, 0.0),
    // Palm.
    ("p palm bark", [0.170, 0.137, 0.094], 0.12, 4.0, 0.0),
    ("p palm scar", [0.085, 0.066, 0.045], 0.12, 3.0, 0.0),
    ("p palm fibre", [0.230, 0.155, 0.080], 0.16, 5.0, 0.0),
    // Jungle.
    ("p rain bark", [0.188, 0.154, 0.111], 0.10, 3.0, 0.0),
    ("p rain dark", [0.115, 0.095, 0.068], 0.12, 3.0, 0.0),
    ("p rain orange", [0.215, 0.118, 0.058], 0.12, 4.0, 0.0),
    ("p vine", [0.070, 0.052, 0.030], 0.12, 3.0, 0.0),
    // Moss.
    ("p moss dark", [0.048, 0.112, 0.033], 0.18, 6.0, 0.0),
    ("p moss light", [0.108, 0.210, 0.052], 0.15, 6.0, 0.0),
    // Woods: the measured set.
    ("p wood spruce", [0.443, 0.356, 0.254], 0.06, 2.0, 0.0),
    ("p wood maple", [0.421, 0.335, 0.248], 0.05, 2.0, 0.0),
    ("p wood beech", [0.405, 0.308, 0.221], 0.07, 2.0, 0.0),
    ("p wood birch", [0.351, 0.248, 0.178], 0.08, 2.0, 0.0),
    ("p wood pine", [0.410, 0.259, 0.146], 0.09, 3.0, 0.0),
    ("p wood larch", [0.400, 0.243, 0.140], 0.09, 3.0, 0.0),
    ("p wood cherry", [0.367, 0.227, 0.140], 0.08, 3.0, 0.0),
    ("p wood oak", [0.308, 0.211, 0.135], 0.09, 3.0, 0.0),
    // Woods: the few shared tones (with the shipped `wood` as the middle one).
    ("p tone pale", [0.445, 0.350, 0.240], 0.07, 2.0, 0.0),
    ("p tone red", [0.305, 0.120, 0.064], 0.09, 3.0, 0.0),
    ("p tone dark", [0.150, 0.086, 0.048], 0.10, 3.0, 0.0),
    ("p tone grey", [0.213, 0.196, 0.171], 0.10, 2.0, 0.0),
    // Woods: the wide builders' set.
    ("p wide white", [0.520, 0.450, 0.330], 0.05, 2.0, 0.0),
    ("p wide straw", [0.500, 0.360, 0.175], 0.07, 2.0, 0.0),
    ("p wide amber", [0.450, 0.205, 0.060], 0.09, 3.0, 0.0),
    ("p wide red", [0.300, 0.085, 0.045], 0.09, 3.0, 0.0),
    ("p wide rose", [0.400, 0.195, 0.150], 0.08, 3.0, 0.0),
    ("p wide umber", [0.180, 0.105, 0.052], 0.10, 3.0, 0.0),
    ("p wide ebony", [0.052, 0.034, 0.026], 0.12, 3.0, 0.0),
    ("p wide olive", [0.235, 0.205, 0.075], 0.09, 4.0, 0.0),
    ("p wide silver", [0.270, 0.262, 0.245], 0.08, 2.0, 0.0),
    // Leaf shades beyond the shipped ones. Measured undersides are about 2x the upper side.
    ("p pale leaves", [0.165, 0.300, 0.110], 0.18, 8.0, 0.28),
    ("p olive leaves", [0.130, 0.190, 0.040], 0.20, 9.0, 0.27),
    ("p gold leaves", [0.175, 0.265, 0.045], 0.20, 9.0, 0.28),
    // Ground under the diorama.
    ("p litter", [0.165, 0.130, 0.075], 0.25, 8.0, 0.0),
];

/// The shipped table with the prototype's rows after it.
pub fn table() -> MaterialTable {
    let mut text = String::from(include_str!(
        "../../../../../../crates/materials/materials.toml"
    ));
    for (n, (name, colour, value, hue, transmission)) in ROWS.iter().enumerate() {
        let walk = *transmission > 0.0;
        let _ = write!(
            text,
            "\n[[material]]\nid = {}\nname = \"{name}\"\ncategory = \"natural\"\n\
             colour = [{}, {}, {}]\nnoise_scale = 1.0\nhue_jitter = {hue:?}\nvalue_jitter = {value:?}\n\
             roughness = 1.0\nmetalness = 0.0\nemissive = [0.0, 0.0, 0.0]\nemissive_intensity = 0.0\n\
             transparency = 0.0\ntransmission = {transmission:?}\nior = 1.0\nhardness = 2.5\n\
             density = 600.0\nfluid = \"none\"\nwalk_through = {walk}\n",
            100 + n,
            colour[0],
            colour[1],
            colour[2],
        );
    }
    MaterialTable::parse(&text).expect("the prototype's table is valid")
}

/// The Material called `name`.
pub fn id(table: &MaterialTable, name: &str) -> Material {
    Material(
        table
            .by_name(name)
            .unwrap_or_else(|| panic!("no Material {name}"))
            .id,
    )
}
