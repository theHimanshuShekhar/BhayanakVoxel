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
                position: [1401959.8325365684, 1355429.8760108643, 451325.7073057767],
                target: [1401945.8240992478, 1355289.9634321071, 451700.7116177377],
                roll: 0.0,
            },
            Key {
                position: [1401935.7365587521, 1355368.6690841361, 451431.8042679295],
                target: [1401921.728121457, 1355228.7568842147, 451806.8074422449],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [1401854, 1355392, 451461],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1401981, 1355246, 451496],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1401811, 1355374, 451644],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1402034, 1355259, 451353],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1401917, 1355287, 451573],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1401915, 1355408, 451382],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1401944, 1355325, 451407],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1401882, 1355352, 451490],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1401953, 1355263, 451534],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1401950, 1355381, 451351],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1401900, 1355361, 451429],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1401924, 1355319, 451457],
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
                    -1093516.2837401088,
                    -1104691.5302733113,
                    -1284063.2161818233,
                ],
                target: [
                    -1094816.9419838712,
                    -1104081.5683342465,
                    -1283354.2131092367,
                ],
                roll: 0.0,
            },
            Key {
                position: [-1094305.417943253, -1104406.4587714686, -1283731.8568661532],
                target: [
                    -1095606.0461879221,
                    -1103796.5094690577,
                    -1283022.8684820672,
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
                position: [580048.7641757419, 1403822.1240520023, 1338545.735150592],
                target: [580328.7415314509, 1403760.0143685804, 1338266.889193986],
                roll: 0.0,
            },
            Key {
                position: [580244.7483247382, 1403778.6472736069, 1338350.5429809678],
                target: [580524.7256804472, 1403716.537590185, 1338071.697024362],
                roll: 0.0,
            },
            Key {
                position: [580636.7166227308, 1403691.6937168164, 1337960.1586417195],
                target: [580916.6939784398, 1403629.5840333945, 1337681.3126851136],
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
                position: [1888505.4832834534, 336234.93697897886, 568564.3525174285],
                target: [1888337.4377826308, 335872.03476812853, 568556.434499164],
                roll: 0.0,
            },
            Key {
                position: [1888421.4605330422, 336053.48587355367, 568560.3935082962],
                target: [1888253.4150322196, 335690.58366270334, 568552.4754900318],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1888582, 336232, 568590],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1888554, 336177, 568537],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1888467, 336093, 568509],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1888433, 336189, 568547],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1888438, 336151, 568523],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1888405, 336123, 568584],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1888395, 336080, 568534],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1888492, 336114, 568514],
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
                position: [1175899.4769200385, 1364933.7422666203, 915583.875306927],
                target: [1175609.7567362238, 1365148.1635847236, 915757.3276445683],
                roll: 0.0,
            },
            Key {
                position: [1175754.616828131, 1365040.952925672, 915670.6014757477],
                target: [1175464.8966443164, 1365255.3742437754, 915844.0538133889],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1175933, 1365001, 915630],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1175891, 1364989, 915684],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1175850, 1365049, 915603],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1175798, 1364984, 915700],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1175808, 1365099, 915663],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1175835, 1364936, 915589],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1175820, 1364935, 915622],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1175791, 1364993, 915596],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1175763, 1364988, 915646],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1175860, 1365013, 915563],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1175823, 1364985, 915701],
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
                position: [1257654.9534837212, 842456.5739424209, 1362714.2749793185],
                target: [1257566.5053672665, 843104.3916415072, 1362180.7783967943],
                roll: 0.0,
            },
            Key {
                position: [1257609.7058629948, 842589.9180025553, 1362563.9490858428],
                target: [1257566.5053672665, 843104.3916415072, 1362180.7783967943],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [1257713, 843364, 1362240],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1257675, 843381, 1362249],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1257744, 843342, 1362223],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1257765, 843416, 1362209],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1257734, 843463, 1362248],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1257375, 842806, 1362135],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1257472, 842786, 1362161],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1257417, 842825, 1362129],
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
                position: [1450764.2288815733, 1351703.1787845315, 286624.3535488995],
                target: [1450756.9876960006, 1351862.3796913533, 285840.3238067987],
                roll: 0.0,
            },
            Key {
                position: [1450767.0991160376, 1351739.0431926097, 286468.39782566106],
                target: [1450759.8579304882, 1351898.2439337915, 285684.368864814],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [1450767, 1351664, 286555],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1450701, 1351747, 286531],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1450796, 1351658, 286451],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1450730, 1351740, 286428],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1450675, 1351814, 286362],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1450720, 1351711, 286586],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1450755, 1351684, 286538],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1450736, 1351717, 286494],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1450776, 1351684, 286436],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1450709, 1351770, 286393],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1450917, 1351646, 285999],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1450614, 1351983, 285948],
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
                position: [1450764.2288815733, 1351703.1787845318, 286624.3535488995],
                target: [1448399.7724689967, 1350328.5580726995, 282250.59482411493],
                roll: 0.0,
            },
            Key {
                position: [1451401.6484650471, 1352577.8987467478, 287423.1759711591],
                target: [1437348.5124321394, 1340303.3238995846, 280765.1048697775],
                roll: 0.0,
            },
            Key {
                position: [1467290.5992111412, 1374121.7120772186, 306711.653136815],
                target: [1396255.698526248, 1308386.8994648524, 288139.4805787662],
                roll: 0.0,
            },
            Key {
                position: [1792104.5487754906, 1796107.1984279572, 656862.1885894093],
                target: [1404102.5324061848, 1407888.6776372418, 511581.54587493156],
                roll: 0.0,
            },
            Key {
                position: [9395280.15431375, 10551029.597201865, 6162693.597449915],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
