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
                position: [1575094.9500078608, 1068993.093463804, -615706.2411678362],
                target: [1574904.8032743281, 1069034.1976365445, -616056.3192544257],
                roll: 0.0,
            },
            Key {
                position: [1575002.3316343639, 1068981.2804510356, -615797.3573212678],
                target: [1574812.1854238908, 1069022.3844684751, -616147.4343395213],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [1575017, 1068909, -615837],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1574901, 1069068, -615849],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1574965, 1068883, -616018],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1574936, 1069100, -615704],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1574915, 1069002, -615932],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1575036, 1068945, -615752],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1574976, 1069005, -615770],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1574982, 1068947, -615859],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1574906, 1069039, -615888],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1575029, 1068988, -615720],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1574999, 1068956, -615799],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1574963, 1068995, -615821],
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
                position: [
                    -238212.21500011775,
                    -1370310.4697402338,
                    -1475680.1804388685,
                ],
                target: [
                    -239326.33636021914,
                    -1369336.7221524713,
                    -1476294.1834759782,
                ],
                roll: 0.0,
            },
            Key {
                position: [
                    -238845.10448038924,
                    -1369798.1871307148,
                    -1476063.7770125023,
                ],
                target: [
                    -239959.20090738093,
                    -1368824.4599533158,
                    -1476677.7651322982,
                ],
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
                position: [473687.22552797577, 975239.1837351558, -1686010.6988479435],
                target: [473587.3906444671, 974854.0826866343, -1685969.1034339846],
                roll: 0.0,
            },
            Key {
                position: [473617.34110951965, 974969.6130011908, -1685981.5820581722],
                target: [473517.50622601097, 974584.5119526692, -1685939.9866442133],
                roll: 0.0,
            },
            Key {
                position: [473477.57227260753, 974430.4715332607, -1685923.3484786297],
                target: [473377.73738909885, 974045.3704847391, -1685881.7530646708],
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
                position: [1731250.9885204001, -103736.53958801094, -1053621.307123877],
                target: [1731016.9210223837, -103759.75925818733, -1053944.8395848286],
                roll: 0.0,
            },
            Key {
                position: [1731133.954771392, -103748.14942309914, -1053783.0733543527],
                target: [1730899.8872733756, -103771.36909327553, -1054106.6058153042],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1731309, -103742, -1053679],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1731262, -103703, -1053712],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1731231, -103804, -1053721],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1731169, -103681, -1053751],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1731198, -103782, -1053796],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1731196, -103737, -1053635],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1731167, -103711, -1053665],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1731148, -103775, -1053696],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1731120, -103731, -1053729],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1731226, -103807, -1053671],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1731197, -103685, -1053744],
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
                position: [1382454.2993026797, 1365187.9654470088, -562808.9048043136],
                target: [1382781.5631709257, 1365000.8857582032, -562942.6940063336],
                roll: 0.0,
            },
            Key {
                position: [1382617.9312368026, 1365094.425602606, -562875.7994053236],
                target: [1382945.1951050486, 1364907.3459138004, -563009.5886073436],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1382528, 1365235, -562839],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1382539, 1365199, -562891],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1382589, 1365172, -562801],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1382557, 1365122, -562920],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1382667, 1365153, -562853],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1382455, 1365138, -562809],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1382483, 1365124, -562849],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1382540, 1365108, -562809],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1382549, 1365083, -562862],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1382537, 1365168, -562771],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1382553, 1365145, -562919],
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
                position: [1713122.3730295566, -894379.3561816037, 626523.8293021304],
                target: [1712794.366459087, -893702.3369997491, 627124.6260179358],
                roll: 0.0,
            },
            Key {
                position: [1713070.1841052074, -894233.1035170634, 626674.3325818861],
                target: [1712794.366459087, -893702.3369997491, 627124.6260179358],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [1713013, -893707, 627361],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1712976, -893721, 627382],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1713042, -893689, 627334],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1713055, -893656, 627399],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1713003, -893676, 627436],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1712570, -893747, 626875],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1712613, -893719, 626818],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1712588, -893715, 626878],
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
                position: [1392971.7224504105, 1413264.3034589123, -279459.91276111687],
                target: [1392964.7712929756, 1413102.06338967, -280243.3218760387],
                roll: 0.0,
            },
            Key {
                position: [1392972.1353315741, 1413233.6842893518, -279616.95903670706],
                target: [1392965.1841741614, 1413071.444375017, -280400.3673683602],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [1392975, 1413200, -279508],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1392902, 1413259, -279561],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1393004, 1413153, -279601],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1392936, 1413219, -279655],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1392887, 1413265, -279746],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1392926, 1413253, -279498],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1392960, 1413208, -279531],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1392940, 1413221, -279584],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1392985, 1413172, -279625],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1392919, 1413236, -279699],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1393135, 1412975, -280014],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1392810, 1413242, -280190],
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
                position: [1392971.722450411, 1413264.3034589128, -279459.912761117],
                target: [1390701.456299566, 1410186.2908294585, -282922.07178851013],
                roll: 0.0,
            },
            Key {
                position: [1393566.55805556, 1414407.5799728138, -279074.36715342704],
                target: [1380073.4078776077, 1399944.212215086, -280258.26539716986],
                roll: 0.0,
            },
            Key {
                position: [1408409.8270258217, 1442421.6938391002, -269935.0679153442],
                target: [1340225.4794669978, 1371852.3805646526, -260600.94024114282],
                roll: 0.0,
            },
            Key {
                position: [1712966.326316462, 1980819.48468155, -116460.61546217659],
                target: [1342098.2377121216, 1551351.543485142, -94320.59601881633],
                roll: 0.0,
            },
            Key {
                position: [8910145.753879847, 12494510.110183533, 1443681.2751010186],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
