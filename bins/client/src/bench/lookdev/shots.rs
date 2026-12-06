//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 14;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 6400000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [5451500.857765724, -2795897.8892929815, -1854415.980377234],
                target: [5451483.824895266, -2796110.2476927303, -1854076.843544407],
                roll: 0.0,
            },
            Key {
                position: [5451464.8326844415, -2795945.7412929544, -1854303.72317734],
                target: [5451447.799813987, -2796158.099485466, -1853964.586656968],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [5451474, -2795884, -1854238],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [5451363, -2796047, -1854251],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [5451489, -2795932, -1854054],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [5451365, -2796029, -1854407],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [5451410, -2796016, -1854158],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [5451472, -2795887, -1854337],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [5451420, -2795956, -1854323],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [5451441, -2795928, -1854220],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [5451384, -2796035, -1854207],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [5451451, -2795914, -1854379],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [5451448, -2795918, -1854285],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [5451415, -2795962, -1854266],
                face: [1, 0, 0],
            },
        ],
        cave: None,
    },
    Shot {
        name: "canyon with haze",
        subject: "a gully with walls of slope and strata: aerial perspective down a long view, the sky seen as a strip, haze in the valley",
        keys: &[
            Key {
                position: [2684745.0183876026, 4414716.602069326, -3788321.1123212758],
                target: [2683684.2244983832, 4414284.40129379, -3789441.083212441],
                roll: 0.0,
            },
            Key {
                position: [2684171.357236423, 4414511.377434217, -3788983.619191884],
                target: [2683110.5705624907, 4414079.179307218, -3790103.581884513],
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
                position: [4045820.4082992906, -4285792.707706818, -2496116.9720776915],
                target: [4045431.415228279, -4285885.176621175, -2496128.543187508],
                roll: 0.0,
            },
            Key {
                position: [4045548.1131495824, -4285857.435946869, -2496125.071854563],
                target: [4045159.1200785707, -4285949.904861226, -2496136.6429643794],
                roll: 0.0,
            },
            Key {
                position: [4045003.5228501656, -4285986.892426969, -2496141.2714083055],
                target: [4044614.529779154, -4286079.361341326, -2496152.842518122],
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
                position: [5110602.716715525, -2854018.87019711, -2581649.1038945867],
                target: [5110549.547519328, -2853808.0541518265, -2581984.8562313276],
                roll: 0.0,
            },
            Key {
                position: [5110576.132117427, -2853913.462174468, -2581816.980062957],
                target: [5110522.96292123, -2853702.646129185, -2582152.732399698],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [5110669, -2854047, -2581700],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [5110669, -2853979, -2581717],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [5110593, -2854023, -2581769],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [5110621, -2853891, -2581770],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [5110612, -2853981, -2581841],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [5110562, -2853978, -2581665],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [5110579, -2853945, -2581694],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [5110538, -2853963, -2581747],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [5110553, -2853905, -2581760],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [5110567, -2854040, -2581728],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [5110639, -2853920, -2581747],
                face: [0, -1, 0],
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
                position: [4513590.175299955, -4147861.426058824, -1833318.2680023925],
                target: [4513565.306805067, -4147938.3989873836, -1833710.003533371],
                roll: 0.0,
            },
            Key {
                position: [4513577.74105251, -4147899.912523104, -1833514.1357678818],
                target: [4513552.872557622, -4147976.8854516633, -1833905.8712988603],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [4513650, -4147921, -1833363],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [4513657, -4147883, -1833413],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [4513579, -4147955, -1833418],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [4513622, -4147852, -1833478],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [4513605, -4147971, -1833507],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [4513554, -4147838, -1833344],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [4513570, -4147823, -1833388],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [4513532, -4147885, -1833417],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [4513555, -4147851, -1833465],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [4513559, -4147927, -1833370],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [4513637, -4147857, -1833463],
                face: [0, -1, 0],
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
                position: [-6167203.080640515, -1872038.6821492773, -399721.97402649175],
                target: [
                    -6167453.6317959875,
                    -1872128.4636521332,
                    -400437.34694854205,
                ],
                roll: 0.0,
            },
            Key {
                position: [-6167270.929786473, -1872061.9789865837, -399863.9540927844],
                target: [
                    -6167453.6317959875,
                    -1872128.4636521332,
                    -400437.34694854205,
                ],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [-6167585, -1872173, -400686],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-6167588, -1872216, -400697],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-6167584, -1872131, -400676],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-6167618, -1872142, -400749],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-6167624, -1872207, -400769],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-6167312, -1872111, -400148],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-6167310, -1872037, -400117],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-6167318, -1872082, -400168],
                face: [-1, 0, 0],
            },
        ],
        cave: None,
    },
    Shot {
        name: "meadow",
        subject: "open grass under the hero light: flower carpets, long shadows, the sky's gradient to a peach horizon",
        keys: &[
            Key {
                position: [4856285.205988603, -3749003.4908758234, -1826267.4553896892],
                target: [4856798.802302074, -3748451.997207553, -1825998.8040158863],
                roll: 0.0,
            },
            Key {
                position: [4856391.20350115, -3748895.7218423923, -1826214.9574181798],
                target: [4856904.79965178, -3748344.2283446076, -1825946.3061274262],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [4856300, -3748926, -1826274],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [4856327, -3748943, -1826171],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [4856366, -3748841, -1826277],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [4856391, -3748858, -1826174],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [4856443, -3748837, -1826075],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4856286, -3748970, -1826218],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4856312, -3748921, -1826251],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4856346, -3748901, -1826206],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4856378, -3748840, -1826245],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4856417, -3748843, -1826133],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [4856655, -3748473, -1826276],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [4856728, -3748580, -1825838],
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
                position: [4856285.205988603, -3749003.4908758234, -1826267.4553896892],
                target: [4850972.097230515, -3740169.6249490497, -1821964.1780290233],
                roll: 0.0,
            },
            Key {
                position: [4856778.924358427, -3750227.006096937, -1826529.7694667042],
                target: [4812334.047882567, -3711213.820599608, -1807528.3473708907],
                roll: 0.0,
            },
            Key {
                position: [4869247.237425511, -3780069.2889286634, -1833058.1172402587],
                target: [4635995.575785762, -3594471.3648538934, -1743050.92070351],
                roll: 0.0,
            },
            Key {
                position: [5135560.295387973, -4343667.37522498, -1965782.6525824955],
                target: [4025720.593553648, -3401098.287113437, -1539136.9672757292],
                roll: 0.0,
            },
            Key {
                position: [12065517.42951728, -14705623.862117007, -5027918.652646273],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
