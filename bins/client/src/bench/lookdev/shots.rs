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
                position: [3536420.620627076, -3856858.9170550667, -3689863.1340673864],
                target: [3536409.5742631704, -3856570.3535641134, -3690140.639183616],
                roll: 0.0,
            },
            Key {
                position: [3536400.6648481144, -3856754.1982565178, -3689929.0215988625],
                target: [3536389.6184842107, -3856465.635024686, -3690206.526444248],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [3536334, -3856772, -3689975],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [3536483, -3856644, -3689963],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [3536284, -3856672, -3690128],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [3536533, -3856717, -3689838],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [3536408, -3856640, -3690040],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [3536375, -3856807, -3689898],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [3536433, -3856744, -3689907],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [3536367, -3856728, -3689988],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [3536450, -3856640, -3689999],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [3536417, -3856801, -3689863],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [3536383, -3856762, -3689937],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [3536417, -3856718, -3689950],
                face: [0, -1, 0],
            },
        ],
        cave: None,
    },
    Shot {
        name: "canyon with haze",
        subject: "a gully with walls of slope and strata: aerial perspective down a long view, the sky seen as a strip, haze in the valley",
        keys: &[
            Key {
                position: [2684745.0183876026, 4414716.602069326, -3788321.1123212758],
                target: [2683684.2244983832, 4414284.40129379, -3789441.083212441],
                roll: 0.0,
            },
            Key {
                position: [2684171.357236423, 4414511.377434217, -3788983.619191884],
                target: [2683110.5705624907, 4414079.179307218, -3790103.581884513],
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
                position: [1531256.0384451856, -3261226.163077212, -5290097.314736956],
                target: [1531039.1568265273, -3260892.248543719, -5290059.059700552],
                roll: 0.0,
            },
            Key {
                position: [1531104.221312125, -3260992.422903767, -5290070.536211474],
                target: [1530887.3396934667, -3260658.5083702737, -5290032.28117507],
                roll: 0.0,
            },
            Key {
                position: [1530800.5870460032, -3260524.9425568767, -5290016.979160509],
                target: [1530583.705427345, -3260191.0280233836, -5289978.724124106],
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
                position: [3572114.957420483, -2626125.4471970852, -4624058.522754359],
                target: [3571742.719169371, -2626054.9554634457, -4624186.856693352],
                roll: 0.0,
            },
            Key {
                position: [3571928.838294927, -2626090.2013302655, -4624122.689723855],
                target: [3571556.6000438146, -2626019.709596626, -4624251.0236628475],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [3572146, -2626158, -4624128],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [3572083, -2626095, -4624146],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [3572031, -2626182, -4624106],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [3571995, -2626051, -4624129],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [3571974, -2626152, -4624153],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [3572051, -2626099, -4624038],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [3572025, -2626071, -4624063],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [3571972, -2626120, -4624059],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [3571947, -2626070, -4624084],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [3572048, -2626178, -4624067],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [3572026, -2626054, -4624138],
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
                position: [2623156.9956824672, -3370051.138525889, -4765453.1514633605],
                target: [2623041.667052001, -3370244.059092526, -4765122.272388828],
                roll: 0.0,
            },
            Key {
                position: [2623099.3313672342, -3370147.5988092073, -4765287.711926094],
                target: [2622984.002736768, -3370340.5193758444, -4764956.832851562],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2623188, -3370108, -4765503],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2623122, -3370126, -4765463],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2623064, -3370135, -4765357],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2623167, -3370169, -4765341],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [2623123, -3370042, -4765379],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [2623090, -3370070, -4765365],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [2623137, -3370087, -4765316],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [2623079, -3370105, -4765292],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [2623073, -3370136, -4765390],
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
                position: [-6167203.080640515, -1872038.6821492773, -399721.97402649175],
                target: [
                    -6167453.6317959875,
                    -1872128.4636521332,
                    -400437.34694854205,
                ],
                roll: 0.0,
            },
            Key {
                position: [-6167270.929786473, -1872061.9789865837, -399863.9540927844],
                target: [
                    -6167453.6317959875,
                    -1872128.4636521332,
                    -400437.34694854205,
                ],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [-6167585, -1872173, -400686],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-6167588, -1872216, -400697],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-6167584, -1872131, -400676],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-6167618, -1872142, -400749],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-6167624, -1872207, -400769],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-6167312, -1872111, -400148],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-6167310, -1872037, -400117],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-6167318, -1872082, -400168],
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
                position: [1954932.7762611797, -4368674.986351895, -4249466.68999565],
                target: [1954167.9526576607, -4368843.316561013, -4249630.426968258],
                roll: 0.0,
            },
            Key {
                position: [1954780.1952849159, -4368709.51189604, -4249500.273439202],
                target: [1954015.3719194373, -4368877.842050428, -4249664.010358572],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [1954865, -4368692, -4249427],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1954827, -4368631, -4249507],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1954770, -4368742, -4249421],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1954732, -4368681, -4249501],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1954656, -4368644, -4249576],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1954884, -4368639, -4249474],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1954846, -4368682, -4249446],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1954798, -4368673, -4249478],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1954751, -4368726, -4249446],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1954694, -4368669, -4249532],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1954351, -4368950, -4249400],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1954238, -4368672, -4249743],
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
                position: [1954932.7762611802, -4368674.986351897, -4249466.689995651],
                target: [1947943.9872597225, -4362429.269101716, -4243391.400006656],
                roll: 0.0,
            },
            Key {
                position: [1955860.2455275364, -4369130.310618454, -4250328.105442605],
                target: [1933150.7430779298, -4327693.687811532, -4210018.113987041],
                roll: 0.0,
            },
            Key {
                position: [1978368.7464837392, -4380615.0647398075, -4271543.849772622],
                target: [1878966.9303059408, -4169372.8305772976, -4065559.2625889727],
                roll: 0.0,
            },
            Key {
                position: [2395283.1492243735, -4624944.722206294, -4687075.616632544],
                target: [1873704.928415221, -3624300.98452683, -3672961.4222273994],
                roll: 0.0,
            },
            Key {
                position: [9521039.124136247, -10925977.420874448, -13306339.721898282],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
