//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 10;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 6400000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [1762427.3171230368, -2894918.982924567, 5431358.196494652],
                target: [1762421.811308886, -2894556.949327381, 5431529.37289641],
                roll: 0.0,
            },
            Key {
                position: [1762427.2053961966, -2894812.9019168373, 5431414.295640455],
                target: [1762421.6995820466, -2894450.868650476, 5431585.471865886],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [1762499, -2894777, 5431389],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1762321, -2894722, 5431457],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1762558, -2894613, 5431464],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1762265, -2894855, 5431409],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1762408, -2894656, 5431462],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1762449, -2894850, 5431358],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1762378, -2894810, 5431387],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1762458, -2894743, 5431411],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1762358, -2894687, 5431456],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1762398, -2894870, 5431352],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1762439, -2894798, 5431386],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1762398, -2894764, 5431408],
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
                position: [-236793.52590836847, 4409883.7992340075, 4645749.013503143],
                target: [-236790.5705361104, 4410989.136823893, 4644589.429071688],
                roll: 0.0,
            },
            Key {
                position: [-236793.77066751916, 4410541.07340296, 4645134.160566835],
                target: [-236790.81529526433, 4411646.4028464975, 4643974.583869224],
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
                position: [821967.3134449662, -4066208.983190188, 4880902.881820791],
                target: [822067.6537549399, -4065826.3150895224, 4880962.016809817],
                roll: 0.0,
            },
            Key {
                position: [822037.5516619479, -4065941.1155197225, 4880944.27631311],
                target: [822137.8919719215, -4065558.4474190567, 4881003.411302136],
                roll: 0.0,
            },
            Key {
                position: [822178.028095911, -4065405.38017879, 4881027.065297747],
                target: [822278.3684058847, -4065022.7120781243, 4881086.200286773],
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
                position: [1294933.960444025, -4436457.660633498, 4427247.3176248055],
                target: [1295193.989528531, -4436234.666846852, 4427453.857321543],
                roll: 0.0,
            },
            Key {
                position: [1295063.974986278, -4436346.163740175, 4427350.587473175],
                target: [1295324.004070784, -4436123.169953529, 4427557.127169912],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1294960, -4436447, 4427349],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1295049, -4436451, 4427298],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1294988, -4436357, 4427364],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1295091, -4436416, 4427366],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1294951, -4436404, 4427236],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1294961, -4436380, 4427278],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1295029, -4436377, 4427265],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1295020, -4436335, 4427307],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1295022, -4436455, 4427252],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1294981, -4436383, 4427364],
                face: [1, 0, 0],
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
                position: [1380858.7952254114, -4358973.44600621, 4475700.501158097],
                target: [1381127.939346012, -4359239.827820216, 4475571.651744002],
                roll: 0.0,
            },
            Key {
                position: [1380993.3672857117, -4359106.636913213, 4475636.076451049],
                target: [1381262.5114063122, -4359373.01872722, 4475507.227036954],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1380892, -4359048, 4475757],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1380954, -4359038, 4475739],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1380890, -4359108, 4475680],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1381008, -4359040, 4475678],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [1380967, -4359161, 4475678],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1380876, -4358968, 4475656],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1380924, -4358982, 4475655],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1380904, -4359046, 4475621],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [1380966, -4359041, 4475621],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1380855, -4359059, 4475669],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [1381001, -4359039, 4475699],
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
                position: [-5118964.473814519, -587319.7087184663, 3805330.422067932],
                target: [-5119238.9690732695, -588052.6292357647, 3805426.0827292176],
                roll: 0.0,
            },
            Key {
                position: [-5119020.030613154, -587468.3125473048, 3805349.742703734],
                target: [-5119238.9690732695, -588052.6292357647, 3805426.0827292176],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [-5119370, -588295, 3805488],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-5119349, -588310, 3805521],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-5119389, -588280, 3805455],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-5119420, -588352, 3805467],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-5119393, -588380, 3805518],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-5119073, -587772, 3805381],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-5119107, -587733, 3805324],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-5119101, -587790, 3805362],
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
                position: [1868352.2553875882, -4306024.428137779, 4353978.687160298],
                target: [1868890.3994007488, -4306303.82970817, 4353456.733346669],
                roll: 0.0,
            },
            Key {
                position: [1868460.423462409, -4306081.550306058, 4353875.551231174],
                target: [1868998.567306549, -4306360.951787068, 4353353.597578475],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [1868356, -4306049, 4353903],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1868451, -4305999, 4353913],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1868396, -4306110, 4353825],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1868491, -4306061, 4353835],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1868600, -4306040, 4353813],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1868390, -4305997, 4353942],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1868383, -4306043, 4353898],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1868437, -4306041, 4353876],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1868430, -4306098, 4353823],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1868539, -4306057, 4353821],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1868589, -4306378, 4353491],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1868966, -4306132, 4353565],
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
                position: [1868352.2553875882, -4306024.428137779, 4353978.687160298],
                target: [1868008.1159160892, -4300434.771754449, 4344311.002120557],
                roll: 0.0,
            },
            Key {
                position: [1868489.6240570713, -4306399.693192055, 4355263.156695819],
                target: [1853077.1682776595, -4266119.94185042, 4310542.676314492],
                roll: 0.0,
            },
            Key {
                position: [1872024.6006704422, -4315954.873558206, 4386645.356563154],
                target: [1783969.9403511048, -4108370.9827854945, 4171826.734207301],
                roll: 0.0,
            },
            Key {
                position: [1952132.59676069, -4525515.535448486, 4983175.563636117],
                target: [1531603.085876318, -3546833.575307774, 3902268.3099722452],
                roll: 0.0,
            },
            Key {
                position: [4305142.65864894, -10297620.252992686, 16204462.289246358],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
