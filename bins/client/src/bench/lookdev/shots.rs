//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 13;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 6400000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [1454981.4694172896, -2876681.070506342, 5531380.007141248],
                target: [1454976.924177322, -2877026.961171272, 5531178.168124435],
                roll: 0.0,
            },
            Key {
                position: [1454977.5205807232, -2876779.7265563067, 5531309.6269503385],
                target: [1454972.9753407566, -2877125.6168886544, 5531107.788106494],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [1454893, -2876793, 5531292],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1455064, -2876836, 5531201],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1454836, -2876961, 5531225],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1455126, -2876714, 5531269],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1454978, -2876903, 5531200],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1454943, -2876720, 5531325],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1455009, -2876752, 5531278],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1454930, -2876820, 5531259],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1455026, -2876869, 5531199],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1454992, -2876697, 5531325],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1454951, -2876768, 5531288],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1454988, -2876795, 5531254],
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
                position: [-704301.4617747444, 3474302.7605186943, -5361158.400572584],
                target: [-705417.247329559, 3473242.606979142, -5361602.824920526],
                roll: 0.0,
            },
            Key {
                position: [-704899.698260923, 3473561.4932248727, -5361184.727819796],
                target: [-706015.475941949, 3472501.3468054757, -5361629.148588845],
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
                position: [832232.776856717, -2822558.6790492474, 5685200.10728898],
                target: [832510.3365480653, -2822332.3308413117, 5685021.986244454],
                roll: 0.0,
            },
            Key {
                position: [832427.0686406607, -2822400.2353036925, 5685075.422557811],
                target: [832704.6283320091, -2822173.887095757, 5684897.301513285],
                roll: 0.0,
            },
            Key {
                position: [832815.6522085484, -2822083.3478125827, 5684826.053095476],
                target: [833093.2118998967, -2821856.999604647, 5684647.93205095],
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
                position: [-3022125.3939058697, 4045327.9243284003, 3980080.5298735336],
                target: [-3021759.4935695995, 4045261.5165333454, 3980743.8783097556],
                roll: 0.0,
            },
            Key {
                position: [-3022051.4584338493, 4045317.9255413264, 3980223.81981101],
                target: [-3021759.4935695995, 4045261.5165333454, 3980743.8783097556],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [-3021707, 4045317, 3981017],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-3021684, 4045355, 3981025],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-3021729, 4045279, 3981009],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-3021699, 4045279, 3981080],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-3021665, 4045338, 3981097],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-3021818, 4045237, 3980433],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-3021877, 4045190, 3980425],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-3021824, 4045210, 3980455],
                face: [0, 1, 0],
            },
        ],
        cave: None,
    },
    Shot {
        name: "meadow",
        subject: "open grass under the hero light: flower carpets, long shadows, the sky's gradient to a peach horizon",
        keys: &[
            Key {
                position: [1769562.8053228757, -4375433.90290826, 4325380.550074907],
                target: [1769560.0412139888, -4375989.490241064, 4324804.863462824],
                roll: 0.0,
            },
            Key {
                position: [1769562.411173756, -4375545.413282332, 4325265.800020526],
                target: [1769559.6470648698, -4376101.000439432, 4324690.113586184],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [1769515, -4375461, 4325323],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1769611, -4375468, 4325275],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1769477, -4375540, 4325260],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1769572, -4375547, 4325211],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1769650, -4375589, 4325140],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1769582, -4375432, 4325323],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1769534, -4375470, 4325305],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1769563, -4375499, 4325262],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1769505, -4375547, 4325240],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1769601, -4375569, 4325178],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1769323, -4375880, 4324979],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1769745, -4375876, 4324806],
                face: [0, -1, 0],
            },
        ],
        cave: None,
    },
    Shot {
        name: "pull-out to the Planet",
        subject: "the Zoom's far end: aerial perspective at every scale, the atmosphere's edge, the Planet as a disc",
        keys: &[
            Key {
                position: [1769562.8053228757, -4375433.90290826, 4325380.550074907],
                target: [1766678.770798721, -4371110.344367705, 4315491.027262367],
                roll: 0.0,
            },
            Key {
                position: [1770173.4122847146, -4375750.023755566, 4326536.743288886],
                target: [1753033.78192052, -4336166.887643052, 4281828.123416548],
                roll: 0.0,
            },
            Key {
                position: [1785053.5306540255, -4383894.623844235, 4354836.70029788],
                target: [1698634.998200128, -4174336.206753284, 4141302.139980434],
                roll: 0.0,
            },
            Key {
                position: [2065140.2800991833, -4569129.251884094, 4896519.998323747],
                target: [1618024.2938630823, -3582087.02044659, 3834163.554998803],
                roll: 0.0,
            },
            Key {
                position: [7152808.722641639, -10046596.592253689, 15331274.732094068],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
