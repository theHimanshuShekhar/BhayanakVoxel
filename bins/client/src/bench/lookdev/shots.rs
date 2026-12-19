//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 25;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 2000000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [1314791.3463249952, 1191721.5181007741, -926000.6559887681],
                target: [1315079.8089224207, 1191502.1329084353, -925830.1876126128],
                roll: 0.0,
            },
            Key {
                position: [1314858.1946176137, 1191637.8554527923, -925935.647792024],
                target: [1315146.6563109658, 1191418.4708824235, -925765.1798991566],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [1314871, 1191674, -925864],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1314932, 1191523, -925973],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1315007, 1191618, -925743],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1314827, 1191560, -926077],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1314977, 1191547, -925878],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1314811, 1191686, -925935],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1314849, 1191617, -925970],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1314901, 1191630, -925878],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1314954, 1191532, -925930],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1314796, 1191666, -925983],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1314856, 1191648, -925919],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1314886, 1191603, -925935],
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
                position: [-244017.48342595904, -1343072.8893119586, -1479337.67470862],
                target: [-242884.73916531322, -1343949.15085152, -1478619.6865291917],
                roll: 0.0,
            },
            Key {
                position: [
                    -243391.32917205477,
                    -1343626.5055597092,
                    -1479000.6632033617,
                ],
                target: [-242258.6100179516, -1344502.7463171564, -1478282.689761309],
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
                position: [466916.5171381111, 703635.7868538403, -1828956.053052314],
                target: [467214.32754134847, 703441.0782521281, -1828773.3031572583],
                roll: 0.0,
            },
            Key {
                position: [467124.9844203773, 703499.4908326418, -1828828.128125775],
                target: [467422.79482361465, 703304.7822309296, -1828645.3782307191],
                roll: 0.0,
            },
            Key {
                position: [467541.91898490954, 703226.8987902446, -1828572.278272697],
                target: [467839.7293881469, 703032.1901885323, -1828389.5283776412],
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
                position: [1560825.992483049, 1039666.9143750888, -702315.3950967762],
                target: [1561176.3494195403, 1039599.1210091352, -702496.0994868309],
                roll: 0.0,
            },
            Key {
                position: [1561001.1709512947, 1039633.017692112, -702405.7472918036],
                target: [1561351.527887786, 1039565.2243261584, -702586.4516818583],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1560919, 1039695, -702418],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1560972, 1039668, -702327],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1560938, 1039649, -702435],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1561063, 1039673, -702385],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1560852, 1039624, -702369],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1560910, 1039617, -702315],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1560916, 1039659, -702293],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1560934, 1039662, -702434],
                face: [0, 0, 1],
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
                position: [1764496.5534155502, -31248.355346825476, -956559.1299279127],
                target: [1764159.2164812433, -31463.093243796608, -956568.6917455643],
                roll: 0.0,
            },
            Key {
                position: [1764327.8849483966, -31355.724295311044, -956563.9108367385],
                target: [1763990.5480140897, -31570.462192282175, -956573.4726543901],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1764567, -31261, -956607],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1764454, -31272, -956633],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1764471, -31337, -956543],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1764342, -31303, -956606],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1764432, -31374, -956570],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1764373, -31271, -956559],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1764366, -31337, -956509],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1764289, -31332, -956546],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1764480, -31317, -956525],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1764386, -31279, -956620],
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
                position: [-1881667.8532386248, -726314.678496202, -101725.72728917259],
                target: [-1881979.1066664206, -725807.1091025432, -101167.05514980952],
                roll: 0.0,
            },
            Key {
                position: [-1881646.131809892, -726162.0274822057, -101592.28637826137],
                target: [-1881979.1066664206, -725807.1091025432, -101167.05514980952],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [-1882247, -725764, -101047],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-1882287, -725742, -101070],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-1882209, -725787, -101024],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-1882305, -725769, -100979],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-1882359, -725730, -101010],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-1881712, -725860, -101337],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-1881688, -725925, -101307],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-1881705, -725864, -101301],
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
                position: [1387191.2477103374, 1422674.6752180348, -249133.0422044785],
                target: [1387761.3027124146, 1422121.718663065, -249036.21068625],
                roll: 0.0,
            },
            Key {
                position: [1387306.5551023278, 1422565.409611488, -249113.9080528404],
                target: [1387876.6095281818, 1422012.4536016963, -249017.0766300813],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [1387213, 1422619, -249084],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1387237, 1422570, -249175],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1387286, 1422559, -249032],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1387310, 1422509, -249125],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1387365, 1422438, -249193],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1387196, 1422617, -249153],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1387227, 1422601, -249101],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1387261, 1422560, -249123],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1387300, 1422538, -249059],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1387338, 1422475, -249149],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1387602, 1422284, -248821],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1387678, 1422116, -249238],
                face: [0, 1, 0],
            },
        ],
        cave: None,
    },
    Shot {
        name: "pull-out to the Planet",
        subject: "the Zoom's far end: aerial perspective at every scale, the atmosphere's edge, the Planet as a disc",
        keys: &[
            Key {
                position: [1387191.2477103379, 1422674.6752180352, -249133.04220447855],
                target: [1387810.6106776344, 1417631.1854072867, -248249.84664208707],
                roll: 0.0,
            },
            Key {
                position: [1387566.1974272178, 1423860.6634391155, -249645.29277721694],
                target: [1376988.1223958563, 1407371.3558896533, -246754.80290904545],
                roll: 0.0,
            },
            Key {
                position: [1397130.2324366085, 1452904.0810579073, -262040.82130001843],
                target: [1332237.2007264204, 1379968.532590545, -248900.02530671423],
                roll: 0.0,
            },
            Key {
                position: [1608055.2497672767, 2009839.6243958133, -489009.2940687465],
                target: [1262161.3841246522, 1572558.2219482143, -382761.21537402057],
                roll: 0.0,
            },
            Key {
                position: [7484192.274277253, 12804897.18248719, -4191558.549200575],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
