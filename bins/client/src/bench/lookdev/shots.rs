//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 21;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 6400000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [-497704.733539038, 4323045.835737482, -4693932.37973362],
                target: [-497304.38946716156, 4323053.398453446, -4693940.591276753],
                roll: 0.0,
            },
            Key {
                position: [-497581.8759698316, 4323024.17884598, -4693908.864835067],
                target: [-497181.53227177885, 4323031.741542196, -4693917.076356756],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [-497561, 4323077, -4693848],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-497481, 4322949, -4693975],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-497382, 4323130, -4693818],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-497621, 4322900, -4694011],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-497422, 4323018, -4693917],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-497641, 4323036, -4693878],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-497591, 4322987, -4693928],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-497521, 4323050, -4693877],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-497451, 4322979, -4693950],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-497661, 4323002, -4693915],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-497581, 4323032, -4693888],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-497541, 4323005, -4693917],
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
                position: [5305632.922342937, -3593046.767849068, -102407.45307492878],
                target: [5304932.077932575, -3593970.3056625053, -101301.87132773992],
                roll: 0.0,
            },
            Key {
                position: [5304270.866953878, -3592910.758940265, -101766.93808844312],
                target: [5303570.027000161, -3593834.2899532225, -100661.3640962324],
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
                position: [-1667637.5994055558, 4063860.079392533, -4660180.392209537],
                target: [-1667752.9251516892, 4063481.9053902123, -4660241.091437274],
                roll: 0.0,
            },
            Key {
                position: [-1667718.3274278492, 4063595.3575909087, -4660222.881668952],
                target: [-1667833.6531739826, 4063217.183588588, -4660283.580896689],
                roll: 0.0,
            },
            Key {
                position: [-1667879.7834724362, 4063065.91398766, -4660307.860587783],
                target: [-1667995.1092185697, 4062687.7399853393, -4660368.5598155195],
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
                position: [-1281401.1683637486, 5061434.177730003, -3701454.5227199383],
                target: [-1281716.1044607775, 5061304.229929399, -3701244.930678328],
                roll: 0.0,
            },
            Key {
                position: [-1281558.6364122631, 5061369.203829701, -3701349.7266991334],
                target: [-1281873.572509292, 5061239.256029096, -3701140.134657523],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-1281435, 5061498, -3701496],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-1281458, 5061494, -3701421],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-1281501, 5061403, -3701465],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-1281506, 5061427, -3701335],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-1281566, 5061407, -3701427],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [-1281423, 5061382, -3701405],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [-1281447, 5061389, -3701364],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [-1281496, 5061346, -3701395],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [-1281515, 5061355, -3701336],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [-1281466, 5061388, -3701476],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [-1281494, 5061448, -3701356],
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
                position: [-400822.6817822429, 4206601.597016317, -4817205.985302031],
                target: [-400512.16464020754, 4206849.685523917, -4817251.054103865],
                roll: 0.0,
            },
            Key {
                position: [-400667.4232112252, 4206725.641270117, -4817228.519702949],
                target: [-400356.90606918983, 4206973.729777717, -4817273.588504783],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-400813, 4206673, -4817275],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-400752, 4206658, -4817291],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-400773, 4206732, -4817215],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-400681, 4206661, -4817264],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-400705, 4206788, -4817257],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [-400789, 4206595, -4817175],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [-400746, 4206604, -4817199],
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
                position: [-4042893.552601588, 3062462.487933796, -3955601.5354224155],
                target: [-4042303.3900252217, 3062808.639237224, -3956048.638573141],
                roll: 0.0,
            },
            Key {
                position: [-4042736.3784859823, 3062520.02561978, -3955675.8534458755],
                target: [-4042303.3900252217, 3062808.639237224, -3956048.638573141],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [-4042278, 3062994, -3956289],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-4042262, 3062961, -3956310],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-4042291, 3063026, -3956265],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-4042265, 3063074, -3956326],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-4042262, 3063044, -3956385],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-4042378, 3062598, -3955825],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-4042412, 3062650, -3955778],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-4042349, 3062619, -3955804],
                face: [0, 0, -1],
            },
        ],
        cave: None,
    },
    Shot {
        name: "meadow",
        subject: "open grass under the hero light: flower carpets, long shadows, the sky's gradient to a peach horizon",
        keys: &[
            Key {
                position: [-662697.1368339381, 4338511.200379077, -4661511.989155898],
                target: [-662696.1017681076, 4337918.813835411, -4662049.7410610765],
                roll: 0.0,
            },
            Key {
                position: [-662696.8815080684, 4338392.406202395, -4661619.200234941],
                target: [-662695.8464422383, 4337800.019841665, -4662156.951969864],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [-662654, 4338446, -4661531],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-662754, 4338413, -4661554],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-662613, 4338373, -4661599],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-662713, 4338339, -4661620],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-662793, 4338273, -4661667],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-662724, 4338458, -4661515],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-662674, 4338431, -4661544],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-662704, 4338392, -4661575],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-662643, 4338356, -4661610],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-662743, 4338306, -4661645],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-662452, 4338049, -4661896],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-662891, 4337938, -4661954],
                face: [0, 0, -1],
            },
        ],
        cave: None,
    },
    Shot {
        name: "pull-out to the Planet",
        subject: "the Zoom's far end: aerial perspective at every scale, the atmosphere's edge, the Planet as a disc",
        keys: &[
            Key {
                position: [-662697.1368339381, 4338511.200379077, -4661511.989155898],
                target: [-661617.0726418459, 4328517.013213264, -4656635.3762144325],
                roll: 0.0,
            },
            Key {
                position: [-663116.2141403407, 4339719.370978025, -4661929.426594441],
                target: [-656695.6190054265, 4294800.518441575, -4619489.266310267],
                roll: 0.0,
            },
            Key {
                position: [-673258.5308657693, 4369268.41267521, -4672542.039195449],
                target: [-640664.5423940794, 4154955.8177318797, -4448926.802577633],
                roll: 0.0,
            },
            Key {
                position: [-859072.4511946656, 4933190.584085814, -4904158.579199732],
                target: [-673077.8095881788, 3862829.38272967, -3844512.249109523],
                roll: 0.0,
            },
            Key {
                position: [-3897265.116253796, 15687706.00922583, -11219291.855735261],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
