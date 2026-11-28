//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 8;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 6400000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [2966073.0747165177, -1444951.001945037, -5487433.367795496],
                target: [2966418.3036399656, -1444899.3050314474, -5487237.040467952],
                roll: 0.0,
            },
            Key {
                position: [2966169.3806597004, -1444931.9546540373, -5487361.0326505285],
                target: [2966514.6092509623, -1444880.2577846632, -5487164.7054909],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [2966169, -1444844, -5487340],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [2966239, -1445008, -5487256],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [2966204, -1444877, -5487310],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [2966091, -1444957, -5487378],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [2966154, -1444905, -5487338],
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
                position: [-3467823.7906425083, 4283365.251952327, 3260192.7525367024],
                target: [-3466435.362522367, 4284001.180218884, 3260676.7758697164],
                roll: 0.0,
            },
            Key {
                position: [-3467070.5022356333, 4283757.18688723, 3260491.0655123824],
                target: [-3465682.0835685083, 4284393.110308652, 3260975.085157624],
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
                position: [2074401.0698250749, -2372346.767429218, -5598116.559090291],
                target: [2074022.4207139155, -2372274.720318137, -5598009.628905577],
                roll: 0.0,
            },
            Key {
                position: [2074136.0154472631, -2372296.334451461, -5598041.707960991],
                target: [2073757.3663361038, -2372224.2873403803, -5597934.777776277],
                roll: 0.0,
            },
            Key {
                position: [2073605.90669164, -2372195.4684959482, -5597892.005702391],
                target: [2073227.2575804805, -2372123.4213848673, -5597785.075517677],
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
                position: [2840288.5670260633, -1858119.8051885613, -5443040.015421105],
                target: [2839920.884503174, -1858002.7513756338, -5443145.409762704],
                roll: 0.0,
            },
            Key {
                position: [2840104.7257646187, -1858061.2782820975, -5443092.712591904],
                target: [2839737.0432417295, -1857944.22446917, -5443198.106933503],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [2840308, -1858139, -5443118],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [2840253, -1858072, -5443123],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [2840197, -1858156, -5443096],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [2840173, -1858024, -5443094],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [2840140, -1858118, -5443138],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [2840231, -1858094, -5443010],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [2840207, -1858062, -5443033],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [2840169, -1858108, -5443036],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [2840126, -1858048, -5443046],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [2840219, -1858163, -5443058],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [2840198, -1858039, -5443103],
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
                position: [2307181.655690445, -1958120.2197900352, -5637512.872728072],
                target: [2307186.2153696595, -1958514.106039352, -5637443.354155556],
                roll: 0.0,
            },
            Key {
                position: [2307183.9355300525, -1958317.1629146936, -5637478.113441815],
                target: [2307188.495209267, -1958711.0491640104, -5637408.594869299],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2307204, -1958158, -5637562],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2307164, -1958212, -5637572],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2307249, -1958228, -5637514],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2307133, -1958274, -5637513],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2307242, -1958316, -5637528],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [2307166, -1958146, -5637466],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [2307142, -1958188, -5637472],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [2307200, -1958225, -5637448],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [2307156, -1958265, -5637451],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [2307246, -1958179, -5637491],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [2307137, -1958260, -5637534],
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
                position: [-6232277.716870169, 322032.1040813094, -1780739.212811011],
                target: [-6232475.113831546, 322540.0698257103, -1781305.430838165],
                roll: 0.0,
            },
            Key {
                position: [-6232315.0839706585, 322135.9695263986, -1780854.291967539],
                target: [-6232475.113831546, 322540.0698257103, -1781305.430838165],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [-6232579, 322703, -1781497],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-6232566, 322682, -1781530],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-6232590, 322725, -1781463],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-6232611, 322776, -1781521],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-6232597, 322748, -1781576],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-6232359, 322326, -1781103],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-6232351, 322353, -1781027],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-6232366, 322362, -1781098],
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
                position: [2415120.9592510606, -2044986.6482371301, -5564200.915316547],
                target: [2414376.311184761, -2045087.575935783, -5564475.5293311225],
                roll: 0.0,
            },
            Key {
                position: [2414972.5415220843, -2045007.2679736451, -5564257.0195248015],
                target: [2414227.8936872683, -2045108.1956397665, -5564531.633450862],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [2415052, -2045021, -5564178],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [2415016, -2044933, -5564229],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [2414960, -2045072, -5564200],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [2414923, -2044983, -5564250],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [2414851, -2044920, -5564310],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [2415071, -2044953, -5564197],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [2415034, -2045005, -5564193],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [2414988, -2044983, -5564221],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [2414942, -2045046, -5564218],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [2414887, -2044961, -5564276],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [2414446, -2044886, -5564507],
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
                position: [2415120.9592510615, -2044986.6482371308, -5564200.915316548],
                target: [2407486.455374597, -2042173.4912795771, -5556546.6010296345],
                roll: 0.0,
            },
            Key {
                position: [2416116.539309071, -2044999.4740985418, -5565105.465948285],
                target: [2389054.083295677, -2025714.423034165, -5512624.380834712],
                roll: 0.0,
            },
            Key {
                position: [2440318.3318370436, -2045567.9824864308, -5587523.985895993],
                target: [2318651.890241743, -1947032.7563499494, -5318367.0988943],
                roll: 0.0,
            },
            Key {
                position: [2891529.3246972216, -2074803.5327889754, -6036673.373650936],
                target: [2262592.507135487, -1626003.287174397, -4730805.093788464],
                roll: 0.0,
            },
            Key {
                position: [10800659.9316561, -3832265.640470401, -15992983.181111239],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
