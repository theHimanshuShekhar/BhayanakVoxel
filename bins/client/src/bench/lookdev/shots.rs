//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 42;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 2000000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [1173026.3367414125, 1264267.4831619128, 1018302.6490997912],
                target: [1173243.8777476975, 1264303.2667992134, 1017968.2908459884],
                roll: 0.0,
            },
            Key {
                position: [1173071.6940426256, 1264256.765225535, 1018185.0627440739],
                target: [1173289.234362126, 1264292.5487178352, 1017850.7054615024],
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
                position: [-1870532.5857905815, -757825.6485951428, -129869.12582597928],
                target: [-1870113.706043535, -758844.5496841869, -128706.01320401632],
                roll: 0.0,
            },
            Key {
                position: [-1869790.1588758768, -758193.3881897667, -129179.74988541282],
                target: [-1869371.2868051936, -759212.2659360627, -128016.66303456448],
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
                position: [1570786.4202474859, -765780.1562989505, 1024433.8975851551],
                target: [1570220.3870454072, -766163.4933474164, 1024946.7124751967],
                roll: 0.0,
            },
            Key {
                position: [1570559.6961618678, -765818.7560075655, 1024485.5349246929],
                target: [1570220.3870454072, -766163.4933474164, 1024946.7124751967],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [1570272, -766351, 1025198],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1570254, -766382, 1025172],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1570279, -766315, 1025216],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1570271, -766365, 1025282],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1570245, -766416, 1025250],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1570208, -765988, 1024662],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1570192, -765901, 1024664],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1570182, -765967, 1024685],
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
                position: [1404664.1524073663, 1364223.4349569136, 429002.0800436845],
                target: [1405060.7160973535, 1363668.7926778605, 429420.6600026776],
                roll: 0.0,
            },
            Key {
                position: [1404740.120243922, 1364109.2553476023, 429084.7752685806],
                target: [1405136.6835312701, 1363554.6136151727, 429503.3548078087],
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
                at: [1404667, 1364148, 429053],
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
                position: [1404664.1524073665, 1364223.4349569136, 429002.0800436846],
                target: [1404389.3965307395, 1359265.3038430642, 430403.0642371393],
                roll: 0.0,
            },
            Key {
                position: [1405329.872728464, 1365349.6818835302, 428689.1258707381],
                target: [1393721.1422513511, 1349417.0792004315, 426621.5937243882],
                roll: 0.0,
            },
            Key {
                position: [1421878.9619156753, 1392934.9472608878, 421352.8610762745],
                target: [1354962.7089733712, 1322893.2009749045, 402955.9637734228],
                roll: 0.0,
            },
            Key {
                position: [1756979.976141091, 1922257.7818395072, 304280.6736927917],
                target: [1378163.6296378772, 1503930.631226477, 240050.13299284092],
                roll: 0.0,
            },
            Key {
                position: [9405504.774939839, 12204751.932490414, -431591.2200430797],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
