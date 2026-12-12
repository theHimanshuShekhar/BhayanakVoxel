//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 17;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 6400000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [5451501.352170577, -2795897.2306162314, -1854416.0163233182],
                target: [5451484.3192989575, -2796109.5890573845, -1854076.8795164756],
                roll: 0.0,
            },
            Key {
                position: [5451465.32735402, -2795945.08276975, -1854303.7592221338],
                target: [5451448.294482404, -2796157.4410036653, -1853964.6227277464],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [5451475, -2795883, -1854238],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [5451363, -2796046, -1854251],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [5451489, -2795931, -1854054],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [5451365, -2796029, -1854407],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [5451411, -2796015, -1854158],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [5451472, -2795886, -1854337],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [5451420, -2795956, -1854323],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [5451442, -2795927, -1854220],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [5451384, -2796034, -1854207],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [5451451, -2795914, -1854379],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [5451449, -2795917, -1854285],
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
                position: [4045858.8450104464, -4285783.570780696, -2496115.8287272337],
                target: [4045469.8519394347, -4285876.039695053, -2496127.39983705],
                roll: 0.0,
            },
            Key {
                position: [4045586.549860738, -4285848.299020747, -2496123.928504105],
                target: [4045197.5567897265, -4285940.767935104, -2496135.4996139216],
                roll: 0.0,
            },
            Key {
                position: [4045041.9595613214, -4285977.755500847, -2496140.1280578477],
                target: [4044652.9664903097, -4286070.224415204, -2496151.699167664],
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
                position: [4879013.773317063, -3661015.4065846265, -1932426.8030004052],
                target: [4878871.498075329, -3660935.316824824, -1932791.9651369476],
                roll: 0.0,
            },
            Key {
                position: [4878942.635696196, -3660975.3617047253, -1932609.3840686765],
                target: [4878800.360454462, -3660895.271944923, -1932974.5462052189],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [4879071, -3661060, -1932470],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [4879066, -3661001, -1932513],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [4878980, -3661064, -1932528],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [4879002, -3660937, -1932569],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [4878980, -3661048, -1932610],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [4878968, -3660983, -1932451],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [4878969, -3660952, -1932488],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [4878928, -3660997, -1932525],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [4878934, -3660952, -1932563],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [4878968, -3661058, -1932483],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [4879022, -3660955, -1932556],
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
                position: [5516774.979597556, -2835963.658659391, -1579838.1937104743],
                target: [5516848.090320895, -2835862.8091187757, -1579458.0829472875],
                roll: 0.0,
            },
            Key {
                position: [5516811.534959226, -2835913.2338890834, -1579648.1383288808],
                target: [5516884.645682565, -2835812.384348468, -1579268.027565694],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [5516855, -2835998, -1579840],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [5516826, -2836012, -1579774],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [5516856, -2835905, -1579774],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [5516788, -2835978, -1579681],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [5516879, -2835916, -1579695],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [5516740, -2835932, -1579788],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [5516752, -2835949, -1579747],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [5516782, -2835895, -1579726],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [5516764, -2835916, -1579672],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [5516819, -2835903, -1579802],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [5516798, -2835996, -1579702],
                face: [0, 1, 0],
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
                position: [4175781.8506174525, -4077737.0863201856, -2626836.0408734586],
                target: [4176204.0338179967, -4077114.105904303, -2627107.6228069616],
                roll: 0.0,
            },
            Key {
                position: [4175868.4150078325, -4077614.5668883584, -2626891.695758891],
                target: [4176290.5980744157, -4076991.5866651568, -2627163.2776062484],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [4175771, -4077670, -2626878],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [4175847, -4077639, -2626807],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [4175804, -4077594, -2626946],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [4175878, -4077561, -2626875],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [4175964, -4077499, -2626835],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4175797, -4077685, -2626810],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4175792, -4077655, -2626867],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4175836, -4077616, -2626860],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4175830, -4077578, -2626928],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4175914, -4077530, -2626863],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [4175950, -4077251, -2627230],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [4176255, -4077162, -2626904],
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
                position: [4175781.8506174525, -4077737.0863201856, -2626836.0408734586],
                target: [4171116.2024718076, -4068013.1658733757, -2623931.0058288057],
                roll: 0.0,
            },
            Key {
                position: [4176381.810800743, -4078940.9391418723, -2626854.538499831],
                target: [4138066.9502533646, -4036393.5679527423, -2602785.212683898],
                roll: 0.0,
            },
            Key {
                position: [4191313.232544463, -4108353.284317717, -2627633.3812106266],
                target: [3990441.916806515, -3906524.696706791, -2501735.3246459262],
                roll: 0.0,
            },
            Key {
                position: [4494869.21891891, -4667423.180288131, -2666050.363859784],
                target: [3523380.9341049395, -3654480.871581296, -2089913.5196695647],
                roll: 0.0,
            },
            Key {
                position: [11497879.002217937, -15182983.662073413, -4935844.788236977],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
