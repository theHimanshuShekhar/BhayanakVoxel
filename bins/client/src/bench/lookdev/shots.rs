//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 14;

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
                position: [2684745.018737137, 4414716.602242404, -3788321.1121434197],
                target: [2683684.2248479375, 4414284.401466955, -3789441.0830346374],
                roll: 0.0,
            },
            Key {
                position: [2684172.189690567, 4414512.7461107, -3788984.7935871645],
                target: [2683111.403016655, 4414080.547983788, -3790104.7562798467],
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
                position: [4598057.491383928, 2557718.3085692874, 3740730.4341282286],
                target: [4598221.580654736, 2557183.894533271, 3741291.565231311],
                roll: 0.0,
            },
            Key {
                position: [4598044.752505175, 2557578.0111509804, 3740811.1155982595],
                target: [4598221.580654736, 2557183.894533271, 3741291.565231311],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [4598358, 2557078, 3741526],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4598408, 2557066, 3741526],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4598302, 2557087, 3741522],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [4598334, 2557046, 3741587],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [4598419, 2557030, 3741599],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [4598098, 2557306, 3741010],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [4598025, 2557346, 3741014],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [4598081, 2557304, 3741042],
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
