//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 24;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 2000000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [1269217.5387648395, -888006.5667189049, -1269838.512377708],
                target: [1269204.8655197094, -888325.4994000829, -1269596.6005472108],
                roll: 0.0,
            },
            Key {
                position: [1269195.0689614883, -888089.1854280733, -1269747.261984183],
                target: [1269182.395716381, -888408.1171273198, -1269505.3508403911],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [1269235, -888061, -1269672],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1269097, -888193, -1269722],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1269062, -888108, -1269845],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1269165, -888209, -1269639],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1269216, -888027, -1269763],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1269147, -888084, -1269757],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1269204, -888108, -1269671],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1269181, -888032, -1269805],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1269191, -888067, -1269716],
                face: [0, 0, -1],
            },
        ],
        cave: None,
    },
    Shot {
        name: "canyon with haze",
        subject: "a gully with walls of slope and strata: aerial perspective down a long view, the sky seen as a strip, haze in the valley",
        keys: &[
            Key {
                position: [
                    -238231.98236012642,
                    -1370424.0680633606,
                    -1475802.5393205131,
                ],
                target: [-239346.10371867684, -1369450.3204667002, -1476416.542345743],
                roll: 0.0,
            },
            Key {
                position: [-238874.54215375506, -1369966.9609063615, -1476245.656024556],
                target: [-239988.6385795494, -1368993.2337197752, -1476859.6441326835],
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
                position: [619679.4397733046, -1382958.8152784866, -1308449.3843825005],
                target: [619933.5044550519, -1382765.8870536655, -1308208.0757884637],
                roll: 0.0,
            },
            Key {
                position: [619857.2850505278, -1382823.765521112, -1308280.4683666746],
                target: [620111.349732275, -1382630.8372962908, -1308039.1597726378],
                roll: 0.0,
            },
            Key {
                position: [620212.975604974, -1382553.6660063623, -1307942.636335023],
                target: [620467.0402867212, -1382360.7377815412, -1307701.3277409861],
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
                position: [1559109.1282400864, -950737.9773739808, -808531.447065631],
                target: [1559369.7612037847, -950648.4695412789, -808241.5180982634],
                roll: 0.0,
            },
            Key {
                position: [1559239.4447219355, -950693.2234576298, -808386.4825819472],
                target: [1559500.077685634, -950603.7156249279, -808096.5536145796],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1559184, -950771, -808549],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1559193, -950790, -808485],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1559232, -950688, -808490],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1559198, -950755, -808398],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1559290, -950699, -808448],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1559106, -950711, -808487],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1559127, -950723, -808447],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1559169, -950669, -808446],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1559191, -950690, -808383],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1559173, -950685, -808521],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1559198, -950772, -808418],
                face: [0, 1, 0],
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
                position: [1755535.9132111282, -801927.3021725526, -526921.1652286771],
                target: [1755560.9282641076, -802067.5854475255, -526547.4074864332],
                roll: 0.0,
            },
            Key {
                position: [1755548.4207376179, -801997.4438100391, -526734.2863575551],
                target: [1755573.4357905972, -802137.727085012, -526360.5286153111],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1755609, -801967, -526924],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1755577, -802018, -526887],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1755608, -801933, -526823],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1755520, -802036, -526801],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1755619, -801988, -526760],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1755496, -801922, -526871],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1755491, -801961, -526843],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1755528, -801929, -526792],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1755507, -801978, -526765],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1755581, -801899, -526850],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1755538, -802033, -526823],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [-400742, 4206672, -4817167],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [-400689, 4206658, -4817194],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [-400806, 4206691, -4817182],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [-400695, 4206656, -4817279],
                face: [0, 0, 1],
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
                position: [-1996036.9301693244, -420891.9583050117, -374556.5307067296],
                target: [-1995723.6586797514, -420211.673922121, -373908.1713020724],
                roll: 0.0,
            },
            Key {
                position: [-1995870.0797757814, -420712.9666852648, -374387.1842602697],
                target: [-1995723.6586797514, -420211.673922121, -373908.1713020724],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [-1996000, -420135, -373830],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-1996004, -420100, -373853],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-1995992, -420169, -373808],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-1996031, -420124, -373764],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-1996048, -420071, -373796],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-1995448, -420298, -374036],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-1995454, -420370, -374009],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-1995459, -420306, -374002],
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
                position: [1551494.1136140868, -1084280.6150078531, -647727.172600661],
                target: [1551843.4890664897, -1084188.6848825687, -647013.3199230564],
                roll: 0.0,
            },
            Key {
                position: [1551566.7410833505, -1084264.15132193, -647585.5480897166],
                target: [1551916.1161787463, -1084172.2212831494, -646871.6961225407],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [1551513, -1084223, -647676],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1551487, -1084302, -647608],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1551576, -1084179, -647601],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1551550, -1084259, -647533],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1551550, -1084316, -647437],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1551473, -1084284, -647671],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1551513, -1084237, -647653],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1551522, -1084258, -647598],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1551572, -1084202, -647573],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1551556, -1084280, -647488],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1551844, -1083998, -647262],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1551691, -1084345, -647009],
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
                position: [1551494.1136140868, -1084280.6150078531, -647727.172600661],
                target: [1550748.2305473809, -1082081.607215745, -643124.2223077962],
                roll: 0.0,
            },
            Key {
                position: [1551996.597240475, -1085227.4690813702, -648539.9047636006],
                target: [1538737.8185224875, -1074291.435890814, -638741.7716765413],
                roll: 0.0,
            },
            Key {
                position: [1564689.028092309, -1108394.2235021954, -668309.6718000779],
                target: [1490638.0519108227, -1054322.7081400685, -632574.2064784067],
                roll: 0.0,
            },
            Key {
                position: [1835981.987553503, -1551157.704833069, -1037825.4086050915],
                target: [1439879.2749916343, -1214983.3090124046, -810345.8048021435],
                roll: 0.0,
            },
            Key {
                position: [8906775.226583418, -10037007.093077015, -7577348.948659725],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
