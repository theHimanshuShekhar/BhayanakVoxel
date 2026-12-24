//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 27;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 2000000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [1751128.1063790685, 959104.911064223, -146987.26414169747],
                target: [1750916.7441391682, 959441.1703735276, -147038.7974362794],
                roll: 0.0,
            },
            Key {
                position: [1751039.0965337248, 959191.7666968136, -147000.57516915916],
                target: [1750827.734874894, 959528.024969624, -147052.10830489357],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [1751028, 959196, -147082],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1750968, 959282, -146913],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1750970, 959358, -147168],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1751052, 959178, -146837],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1750934, 959316, -147010],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1751064, 959133, -147022],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1751034, 959184, -146959],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1750992, 959227, -147046],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1750951, 959300, -146956],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1751077, 959125, -146970],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1751027, 959183, -147019],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1751003, 959221, -146985],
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
                position: [-1978383.050716447, -209245.723997898, 322919.5485358146],
                target: [-1978602.3919027778, -208112.14490631165, 321808.9907019974],
                roll: 0.0,
            },
            Key {
                position: [-1978228.091721916, -208578.65347811164, 322249.4346621042],
                target: [-1978447.4262574257, -207445.0995149621, 321138.9013419301],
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
                position: [866395.4852024971, 1424065.7952032003, 1128118.0263644226],
                target: [866339.3770959672, 1423709.1952110191, 1128290.329370659],
                roll: 0.0,
            },
            Key {
                position: [866356.2095279262, 1423816.1752086736, 1128238.638468788],
                target: [866300.1014213962, 1423459.5752164924, 1128410.9414750244],
                roll: 0.0,
            },
            Key {
                position: [866277.6581787844, 1423316.93521962, 1128479.862677519],
                target: [866221.5500722545, 1422960.3352274387, 1128652.1656837554],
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
                position: [1394423.0667117906, 1445284.6675862125, 95205.34264204142],
                target: [1394595.1730571592, 1445384.320273349, 95552.39991084633],
                roll: 0.0,
            },
            Key {
                position: [1394509.119884475, 1445334.4939297808, 95378.87127644387],
                target: [1394681.2262298435, 1445434.1466169173, 95725.92854524878],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1394498, 1445358, 95228],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1394531, 1445318, 95262],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1394454, 1445386, 95304],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1394536, 1445285, 95326],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1394522, 1445408, 95371],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1394414, 1445261, 95265],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1394446, 1445250, 95268],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1394420, 1445309, 95313],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1394466, 1445277, 95339],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1394415, 1445349, 95268],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1394541, 1445293, 95309],
                face: [-1, 0, 0],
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
                position: [1342019.5298495868, 1354748.7458825102, 609616.3424011833],
                target: [1341927.8171861402, 1354833.938045681, 609236.4330926663],
                roll: 0.0,
            },
            Key {
                position: [1341973.6735178635, 1354791.3419640956, 609426.3877469249],
                target: [1341881.960854417, 1354876.5341272664, 609046.4784384079],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1342071, 1354809, 609622],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1342013, 1354837, 609585],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1342070, 1354766, 609517],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1341941, 1354822, 609496],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1342053, 1354812, 609455],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1341976, 1354722, 609563],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1341958, 1354756, 609537],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1341992, 1354732, 609482],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1341944, 1354761, 609455],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1342060, 1354734, 609545],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1341960, 1354831, 609519],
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
                position: [1207609.4259124435, 953111.4207925216, 1369699.3766336446],
                target: [1207481.9399438496, 952301.4603186352, 1370047.8641349887],
                roll: 0.0,
            },
            Key {
                position: [1207533.9297234453, 952890.761413685, 1369725.7143056851],
                target: [1207481.9399438496, 952301.4603186352, 1370047.8641349887],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [1207625, 952241, 1370329],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1207642, 952208, 1370299],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1207611, 952277, 1370363],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1207607, 952218, 1370400],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1207637, 952167, 1370361],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1207373, 952392, 1369740],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1207297, 952425, 1369734],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1207342, 952380, 1369758],
                face: [0, 0, 1],
            },
        ],
        cave: None,
    },
    Shot {
        name: "meadow",
        subject: "open grass under the hero light: flower carpets, long shadows, the sky's gradient to a peach horizon",
        keys: &[
            Key {
                position: [1404663.9460708983, 1364223.5634951699, 429002.42064956727],
                target: [1405060.5098222292, 1363668.9211898085, 429421.00051558344],
                roll: 0.0,
            },
            Key {
                position: [1404739.9137217742, 1364109.3836875907, 429085.11579444195],
                target: [1405136.477070466, 1363554.741928853, 429503.6952406933],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [1404648, 1364168, 429060],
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
                at: [1404747, 1364054, 429083],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1404829, 1363980, 429059],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1404673, 1364164, 428991],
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
                at: [1404702, 1364087, 429130],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1404783, 1364020, 429079],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1404811, 1363842, 429505],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1405096, 1363647, 429207],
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
                position: [1404663.9460708983, 1364223.5634951699, 429002.42064956727],
                target: [1404389.1908313632, 1359265.432043436, 430403.40383217315],
                roll: 0.0,
            },
            Key {
                position: [1405329.6662429431, 1365349.8105809924, 428689.46673249843],
                target: [1393720.9380634963, 1349417.2065244287, 426621.93083371536],
                roll: 0.0,
            },
            Key {
                position: [1421878.7517644048, 1392935.0798272395, 421353.20821637416],
                target: [1354962.5092827145, 1322893.3270010387, 402956.2936733005],
                roll: 0.0,
            },
            Key {
                position: [1756979.6945683726, 1922257.9864432893, 304281.14210567146],
                target: [1378163.4092635037, 1503930.7914314817, 240050.49963371354],
                roll: 0.0,
            },
            Key {
                position: [9405503.035799386, 12204753.393602204, -431588.34387686825],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
