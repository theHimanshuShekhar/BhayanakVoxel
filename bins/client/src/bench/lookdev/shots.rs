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
                position: [-2437023.7800514637, -2499241.1782967355, 5365720.916905266],
                target: [-2436754.6227005953, -2499535.2296792567, 5365682.340942401],
                roll: 0.0,
            },
            Key {
                position: [-2436943.560259509, -2499329.935321386, 5365710.506060579],
                target: [-2436674.403153791, -2499623.9864209695, 5365671.930118161],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [-2436971, -2499375, 5365641],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-2436800, -2499340, 5365733],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-2436893, -2499543, 5365600],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-2436858, -2499208, 5365784],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-2436820, -2499433, 5365680],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-2436991, -2499288, 5365672],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-2436912, -2499289, 5365706],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-2436918, -2499384, 5365659],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-2436807, -2499384, 5365709],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-2436972, -2499247, 5365701],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-2436945, -2499328, 5365674],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-2436892, -2499337, 5365692],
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
                position: [6313631.428822951, -922331.515911137, 633304.6738611967],
                target: [6313601.566748021, -921200.3962496921, 634438.7340617817],
                roll: 0.0,
            },
            Key {
                position: [6313440.978145589, -921669.8942754208, 633925.1625452468],
                target: [6313411.115727475, -920538.7824717845, 635059.2147311877],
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
                position: [-3983668.6242132, -3511023.7957984125, 3576347.884778383],
                target: [-3983610.083317198, -3511150.4516779003, 3575973.0097969742],
                roll: 0.0,
            },
            Key {
                position: [-3983627.6455859984, -3511112.454914054, 3576085.472291397],
                target: [-3983569.104689996, -3511239.1107935417, 3575710.597309988],
                roll: 0.0,
            },
            Key {
                position: [-3983545.6883315947, -3511289.7731453367, 3575560.6473174244],
                target: [-3983487.1474355925, -3511416.4290248244, 3575185.7723360155],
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
                position: [-2903195.359505283, -3450899.8326906315, 4549315.751701358],
                target: [-2902949.850290171, -3450951.264862966, 4549627.328268101],
                roll: 0.0,
            },
            Key {
                position: [-2903072.604897727, -3450925.5487767984, 4549471.53998473],
                target: [-2902827.0956826145, -3450976.9809491327, 4549783.116551474],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-2903221, -3450947, 4549390],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-2903195, -3450906, 4549432],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-2903134, -3450989, 4549401],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-2903126, -3450875, 4549461],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-2903103, -3450992, 4549490],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [-2903151, -3450881, 4549316],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [-2903136, -3450863, 4549359],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [-2903091, -3450923, 4549366],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [-2903082, -3450886, 4549415],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [-2903141, -3450971, 4549343],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [-2903148, -3450880, 4549460],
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
                position: [-2849086.9461270315, -3635317.2717514895, 4437728.925407727],
                target: [-2848921.22866922, -3635548.0021711364, 4437447.320724482],
                roll: 0.0,
            },
            Key {
                position: [-2849004.087398126, -3635432.636961313, 4437588.123066104],
                target: [-2848838.3699403144, -3635663.36738096, 4437306.5183828585],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-2849120, -3635382, 4437779],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-2849047, -3635397, 4437750],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-2849120, -3635400, 4437658],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-2848976, -3635409, 4437660],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-2849078, -3635461, 4437631],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [-2849050, -3635314, 4437668],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [-2849014, -3635342, 4437659],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [-2849049, -3635364, 4437600],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [-2848985, -3635381, 4437587],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [-2849126, -3635357, 4437660],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [-2848991, -3635408, 4437688],
                face: [-1, 0, 0],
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
                position: [4810117.623218839, 2819522.7625979874, 3175034.802575937],
                target: [4810686.5069284, 2819791.4438624075, 3174631.3223239356],
                roll: 0.0,
            },
            Key {
                position: [4810234.427284187, 2819577.9509642012, 3174952.227827713],
                target: [4810686.5069284, 2819791.4438624075, 3174631.3223239356],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [4810899, 2819895, 3174524],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4810889, 2819935, 3174516],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4810905, 2819855, 3174531],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [4810969, 2819884, 3174491],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [4810961, 2819947, 3174477],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [4810426, 2819698, 3174760],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [4810436, 2819626, 3174786],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4810457, 2819679, 3174751],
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
                position: [-2866163.9968453697, -2919707.8645935473, 4923624.387653979],
                target: [-2866159.5196481505, -2919015.1934265257, 4924024.745755035],
                roll: 0.0,
            },
            Key {
                position: [-2866164.807167314, -2919571.067217653, 4923707.389963719],
                target: [-2866160.3299700962, -2918878.396265612, 4924107.7479372965],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [-2866113, -2919650, 4923645],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-2866202, -2919593, 4923626],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-2866078, -2919574, 4923712],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-2866167, -2919517, 4923694],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-2866238, -2919429, 4923704],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-2866176, -2919651, 4923607],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-2866131, -2919628, 4923647],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-2866158, -2919579, 4923662],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-2866105, -2919550, 4923711],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-2866194, -2919475, 4923703],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-2865935, -2919231, 4923998],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-2866326, -2919026, 4923886],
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
                position: [-2866163.9968453697, -2919707.8645935473, 4923624.387653979],
                target: [-2861492.721039884, -2911514.378725212, 4917636.7826229455],
                roll: 0.0,
            },
            Key {
                position: [-2866954.2902257224, -2920687.2315978515, 4924099.606176188],
                target: [-2839195.1246747663, -2889000.560429148, 4878442.708304257],
                roll: 0.0,
            },
            Key {
                position: [-2886286.670647254, -2944564.204032426, 4936132.446846443],
                target: [-2746554.9180497876, -2798737.1158240195, 4699104.435488952],
                roll: 0.0,
            },
            Key {
                position: [-3255494.090592098, -3394750.6152529996, 5195360.775178846],
                target: [-2550658.9445113786, -2657069.89680695, 4072130.6917980975],
                roll: 0.0,
            },
            Key {
                position: [-10313775.196206601, -11622033.752209315, 12070213.865862276],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
