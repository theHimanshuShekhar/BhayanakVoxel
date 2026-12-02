//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 11;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 6400000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [-2436999.989544945, -2499216.780416817, 5365668.536120352],
                target: [-2436730.8321940764, -2499510.831799338, 5365629.960157488],
                roll: 0.0,
            },
            Key {
                position: [-2436920.1964172414, -2499305.9750284394, 5365659.064713456],
                target: [-2436651.039311526, -2499600.02612802, 5365620.488771038],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [-2436948, -2499352, 5365590],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-2436776, -2499315, 5365680],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-2436871, -2499521, 5365551],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-2436834, -2499183, 5365730],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-2436797, -2499409, 5365629],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-2436967, -2499264, 5365620],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-2436888, -2499264, 5365655],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-2436896, -2499360, 5365609],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-2436783, -2499359, 5365657],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-2436948, -2499223, 5365649],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-2436921, -2499304, 5365623],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-2436869, -2499313, 5365641],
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
                position: [3934079.9166877074, 3633440.730579632, 3510446.044844654],
                target: [3934030.7659462728, 3634506.972327682, 3509251.419911256],
                roll: 0.0,
            },
            Key {
                position: [3934081.4826826463, 3634067.4876248464, 3509800.1200629855],
                target: [3934032.3319412656, 3635133.72156058, 3508605.5032170033],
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
                position: [3427708.287862169, 3205540.5022382694, -4420072.493186321],
                target: [3427508.1834704997, 3205497.003354666, -4420843.094775947],
                roll: 0.0,
            },
            Key {
                position: [3427674.323646694, 3205538.0807769042, -4420238.822323321],
                target: [3427508.1834704997, 3205497.003354666, -4420843.094775947],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [3427461, 3205499, -4421110],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [3427432, 3205529, -4421115],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [3427489, 3205469, -4421106],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [3427468, 3205463, -4421182],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [3427424, 3205507, -4421195],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [3427552, 3205524, -4420531],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [3427598, 3205467, -4420500],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [3427562, 3205497, -4420554],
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
