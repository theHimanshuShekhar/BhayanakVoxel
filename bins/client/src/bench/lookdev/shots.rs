//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 47;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 2000000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [1173026.325021463, 1264267.47002056, 1018302.6368745248],
                target: [1173243.8660276586, 1264303.253657514, 1017968.2786206267],
                roll: 0.0,
            },
            Key {
                position: [1173071.662459379, 1264256.7306768082, 1018185.0332781929],
                target: [1173289.2027787901, 1264292.5141687617, 1017850.675995526],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [1173119, 1264187, 1018183],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1173054, 1264327, 1018060],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1173220, 1264124, 1018024],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1172945, 1264361, 1018160],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1173140, 1264265, 1018037],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1173026, 1264268, 1018168],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1173111, 1264214, 1018134],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1173094, 1264300, 1018047],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1173018, 1264266, 1018248],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1173071, 1264228, 1018180],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1173066, 1264258, 1018132],
                face: [0, 1, 0],
            },
        ],
        cave: None,
    },
    Shot {
        name: "canyon with haze",
        subject: "a gully with walls of slope and strata: aerial perspective down a long view, the sky seen as a strip, haze in the valley",
        keys: &[
            Key {
                position: [-1870532.1725490834, -757825.4810834674, -129869.09719839586],
                target: [-1870113.292802074, -758844.3821725246, -128705.98457642768],
                roll: 0.0,
            },
            Key {
                position: [-1869790.6094121768, -758193.5708836749, -129179.78098521993],
                target: [-1869371.737341532, -759212.4486299806, -128016.69413437002],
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
                position: [452932.144804976, 1445891.5898838562, 1344218.6035480844],
                target: [453064.06444325735, 1445528.6889661257, 1344323.0072498678],
                roll: 0.0,
            },
            Key {
                position: [453024.48855177296, 1445637.559241445, 1344291.6861393326],
                target: [453156.4081900543, 1445274.6583237145, 1344396.089841116],
                roll: 0.0,
            },
            Key {
                position: [453209.17604536685, 1445129.4979566224, 1344437.8513218295],
                target: [453341.0956836482, 1444766.5970388919, 1344542.2550236129],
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
                position: [1501750.9637451598, 1273661.3892203565, 343680.77384438773],
                target: [1501754.5802918824, 1274009.8900617964, 343877.07484821964],
                roll: 0.0,
            },
            Key {
                position: [1501752.772018521, 1273835.6396410766, 343778.9243463037],
                target: [1501756.3885652437, 1274184.1404825165, 343975.2253501356],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1501812, 1273742, 343766],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1501774, 1273807, 343686],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1501770, 1273769, 343805],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1501801, 1273887, 343747],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1501709, 1273659, 343690],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1501718, 1273681, 343738],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1501709, 1273755, 343700],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1501714, 1273758, 343762],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1501748, 1273752, 343658],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1501784, 1273762, 343799],
                face: [0, 0, -1],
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
                position: [1340092.7554989215, 1402368.269107956, 501418.06733766047],
                target: [1339900.691031101, 1402677.747173699, 501252.73564975767],
                roll: 0.0,
            },
            Key {
                position: [1339996.7232650113, 1402523.0081408275, 501335.40149370907],
                target: [1339804.6587971908, 1402832.4862065706, 501170.06980580627],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1340136, 1402439, 501430],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1340080, 1402475, 501443],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1340102, 1402468, 501339],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1339994, 1402498, 501411],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1340069, 1402549, 501330],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1340043, 1402367, 501391],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1340019, 1402410, 501397],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1340027, 1402431, 501332],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1339978, 1402461, 501352],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1340104, 1402413, 501340],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1340017, 1402496, 501424],
                face: [0, 0, -1],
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
                position: [1742054.2215278936, -75486.33952629856, -1039415.6577000719],
                target: [1741898.5364506813, -74632.50974924362, -1039383.6727104033],
                roll: 0.0,
            },
            Key {
                position: [1741956.2369672088, -75287.81506235233, -1039371.1629806837],
                target: [1741898.5364506813, -74632.50974924362, -1039383.6727104033],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [1742105, -74442, -1039521],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1742146, -74430, -1039500],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1742070, -74454, -1039546],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1742142, -74387, -1039594],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1742196, -74364, -1039558],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1741733, -74862, -1039233],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1741714, -74897, -1039301],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1741705, -74844, -1039253],
                face: [1, 0, 0],
            },
        ],
        cave: None,
    },
    Shot {
        name: "meadow",
        subject: "open grass under the hero light: flower carpets, long shadows, the sky's gradient to a peach horizon",
        keys: &[
            Key {
                position: [1404664.1758285132, 1364223.4575348482, 429002.0869895338],
                target: [1405060.739518469, 1363668.8152558089, 429420.6669485746],
                roll: 0.0,
            },
            Key {
                position: [1404740.1238386228, 1364109.258672563, 429084.77615835646],
                target: [1405136.6871259394, 1363554.616940147, 429503.3556976323],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [1404649, 1364168, 429059],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1404715, 1364110, 428997],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1404677, 1364108, 429144],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1404747, 1364054, 429082],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1404829, 1363979, 429060],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1404674, 1364163, 428991],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1404667, 1364148, 429052],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1404705, 1364103, 429053],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1404702, 1364087, 429129],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1404783, 1364020, 429079],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1404811, 1363841, 429506],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1405096, 1363647, 429206],
                face: [1, 0, 0],
            },
        ],
        cave: None,
    },
    Shot {
        name: "pull-out to the Planet",
        subject: "the Zoom's far end: aerial perspective at every scale, the atmosphere's edge, the Planet as a disc",
        keys: &[
            Key {
                position: [1404664.1758285135, 1364223.4575348485, 429002.0869895338],
                target: [1404389.41991356, 1359265.3263842675, 430403.0711719023],
                roll: 0.0,
            },
            Key {
                position: [1405329.8961496872, 1365349.7044613836, 428689.1328164559],
                target: [1393721.165445646, 1349417.1015597412, 426621.6006030866],
                roll: 0.0,
            },
            Key {
                position: [1421878.9853387815, 1392934.969836754, 421352.8680187682],
                target: [1354962.7312623637, 1322893.222457884, 402955.9703800376],
                roll: 0.0,
            },
            Key {
                position: [1756979.9996008754, 1922257.8043783791, 304280.6805730087],
                target: [1378163.648018348, 1503930.648885592, 240050.13838363095],
                roll: 0.0,
            },
            Key {
                position: [9405504.79914814, 12204751.954384025, -431591.2143992926],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
