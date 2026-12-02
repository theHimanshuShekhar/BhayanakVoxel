//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 11;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 6400000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [1454986.1796249235, -2876690.1427780543, 5531396.505819939],
                target: [1455257.076132881, -2876400.5617819703, 5531452.701270673],
                roll: 0.0,
            },
            Key {
                position: [1455068.7127551, -2876605.7666968964, 5531418.169018652],
                target: [1455339.6090049208, -2876316.1859637806, 5531474.36440053],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [1455130, -2876621, 5531356],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1455062, -2876467, 5531457],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1455294, -2876526, 5531358],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1454924, -2876532, 5531460],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1455164, -2876473, 5531424],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1455041, -2876650, 5531366],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1455027, -2876577, 5531408],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1455130, -2876571, 5531382],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1455110, -2876467, 5531443],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1454993, -2876637, 5531386],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1455075, -2876602, 5531382],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1455075, -2876552, 5531408],
                face: [0, 0, 1],
            },
        ],
        cave: None,
    },
    Shot {
        name: "canyon with haze",
        subject: "a gully with walls of slope and strata: aerial perspective down a long view, the sky seen as a strip, haze in the valley",
        keys: &[
            Key {
                position: [5212443.833453147, 732322.5887549414, 3672331.7600573474],
                target: [5211718.722140181, 731383.5390799361, 3673408.2428703588],
                roll: 0.0,
            },
            Key {
                position: [5212049.492602887, 731796.2731494704, 3672946.82010495],
                target: [5211324.38591855, 730857.229994607, 3674023.2950493176],
                roll: 0.1,
            },
        ],
        frames: 120,
        places: &[],
        cave: None,
    },
    Shot {
        name: "dark descent",
        subject: "daylight to dark: the auto-exposure's adaptation rate, the tone curve's toe, how much a cave shows with no light in it",
        keys: &[
            Key {
                position: [832177.620189858, -2822603.658969201, 5685235.503506154],
                target: [832455.1798812064, -2822377.3107612655, 5685057.382461628],
                roll: 0.0,
            },
            Key {
                position: [832371.9119738018, -2822445.2152236463, 5685110.818774985],
                target: [832649.4716651501, -2822218.8670157106, 5684932.697730459],
                roll: 0.0,
            },
            Key {
                position: [832760.4955416895, -2822128.3277325365, 5684861.44931265],
                target: [833038.0552330378, -2821901.979524601, 5684683.328268124],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
    Shot {
        name: "crystal cave, cyan",
        subject: "a crystal cave lit by its own emissives and nothing else: does the crystal read neon here and pastel by day, bloom, the dark between",
        keys: &[
            Key {
                position: [1334012.2336730384, -4336336.3749156585, 4513871.16892687],
                target: [1334116.0188307296, -4336040.545021694, 4514119.590574237],
                roll: 0.0,
            },
            Key {
                position: [1334064.126251884, -4336188.459968676, 4513995.3797505535],
                target: [1334167.9114095753, -4335892.6300747115, 4514243.80139792],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1334034, -4336377, 4513941],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1334000, -4336327, 4513975],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1334097, -4336294, 4513946],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1333994, -4336226, 4513989],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1334109, -4336252, 4514020],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1334013, -4336275, 4513863],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1334002, -4336251, 4513904],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1334066, -4336226, 4513912],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1334034, -4336190, 4513946],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1334089, -4336304, 4513897],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1333988, -4336254, 4513993],
                face: [1, 0, 0],
            },
        ],
        cave: Some(CavePalette {
            dominant: Hue::Cyan,
            accent: Hue::White,
            bed: Hue::Violet,
        }),
    },
    Shot {
        name: "crystal cave, magenta",
        subject: "a crystal cave lit by its own emissives and nothing else: does the crystal read neon here and pastel by day, bloom, the dark between",
        keys: &[
            Key {
                position: [1271291.1712205515, -3269820.0017725755, 5357439.580392621],
                target: [1271214.9397565303, -3269520.5157708675, 5357693.542788803],
                roll: 0.0,
            },
            Key {
                position: [1271253.0554885408, -3269670.2587717217, 5357566.5615907125],
                target: [1271176.8240245197, -3269370.7727700137, 5357820.523986894],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1271304, -3269848, 5357523],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1271249, -3269811, 5357537],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1271339, -3269751, 5357538],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1271206, -3269728, 5357543],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1271307, -3269710, 5357610],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1271274, -3269766, 5357427],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1271244, -3269748, 5357461],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1271292, -3269703, 5357485],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1271239, -3269681, 5357505],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1271343, -3269763, 5357485],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1271213, -3269753, 5357546],
                face: [1, 0, 0],
            },
        ],
        cave: Some(CavePalette {
            dominant: Hue::Magenta,
            accent: Hue::Red,
            bed: Hue::Amber,
        }),
    },
    Shot {
        name: "sunlit cliff",
        subject: "a rock face in the low sun: slope shading, smooth against face normals, strata colour, a long cast shadow",
        keys: &[
            Key {
                position: [-1155986.5658491722, -2132944.2938265423, -5946940.657669843],
                target: [-1156755.7097750732, -2133009.5858029807, -5947122.700637586],
                roll: 0.0,
            },
            Key {
                position: [-1156142.5141975416, -2132960.9440640784, -5946987.080811246],
                target: [-1156755.7097750732, -2133009.5858029807, -5947122.700637586],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [-1157022, -2133050, -5947235],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-1157031, -2133010, -5947244],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-1157012, -2133089, -5947225],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-1157088, -2133097, -5947249],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-1157107, -2133039, -5947264],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-1156447, -2132937, -5947010],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-1156421, -2133011, -5947008],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-1156470, -2132970, -5947012],
                face: [0, 0, -1],
            },
        ],
        cave: None,
    },
    Shot {
        name: "meadow",
        subject: "open grass under the hero light: flower carpets, long shadows, the sky's gradient to a peach horizon",
        keys: &[
            Key {
                position: [1940466.2751076235, -3502905.024831647, 4995950.402731727],
                target: [1941002.3251797545, -3503264.3082680474, 4995477.469615424],
                roll: 0.0,
            },
            Key {
                position: [1940574.2113059626, -3502978.1917632557, 4995857.68376042],
                target: [1941110.2612097035, -3503337.4750857204, 4995384.750789411],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [1940469, -3502941, 4995880],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1940564, -3502890, 4995880],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1940510, -3503015, 4995813],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1940604, -3502964, 4995812],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1940712, -3502944, 4995784],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1940503, -3502884, 4995908],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1940496, -3502937, 4995873],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1940550, -3502939, 4995852],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1940544, -3503004, 4995808],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1940652, -3502961, 4995797],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1940696, -3503325, 4995514],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1941075, -3503072, 4995549],
                face: [0, 0, 1],
            },
        ],
        cave: None,
    },
    Shot {
        name: "pull-out to the Planet",
        subject: "the Zoom's far end: aerial perspective at every scale, the atmosphere's edge, the Planet as a disc",
        keys: &[
            Key {
                position: [1940466.2751076238, -3502905.0248316475, 4995950.402731728],
                target: [1939994.7127650725, -3499016.78758299, 4985486.138595327],
                roll: 0.0,
            },
            Key {
                position: [1940617.4964019714, -3503058.769769735, 4997278.201893554],
                target: [1924496.853885311, -3470946.6623360263, 4946589.130272569],
                roll: 0.0,
            },
            Key {
                position: [1944494.1104547062, -3507195.0764912264, 5029782.091356078],
                target: [1852921.6071804084, -3339139.203828304, 4784065.751525747],
                roll: 0.0,
            },
            Key {
                position: [2031326.5275694146, -3613267.778168891, 5652188.681373261],
                target: [1593643.2652094534, -2832401.2701894175, 4426631.801918947],
                roll: 0.0,
            },
            Key {
                position: [4525924.74342379, -7407019.713405928, 17658668.22349307],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
