//! The recorded places of the shot list. Written by
//! `finder::record_the_look_dev_sites`; do not edit by hand.

use super::{CavePalette, Hue, Key, Place, Shot, Stamp};

/// The `GENERATOR_VERSION` the places were found on.
pub const RECORDED_FOR: u32 = 9;

/// The seed and radius (Voxels) of the Planet they are on, which a test holds to the client's own.
pub const RECORDED_SEED: u64 = 0xB4A7A9AC;
pub const RECORDED_RADIUS: i32 = 6400000;

pub const SHOTS: [Shot; 8] = [
    Shot {
        name: "forest floor",
        subject: "dappled forest floor at 5 cm: how small a Voxel reads, ferns and leaf litter, soft sun through a canopy",
        keys: &[
            Key {
                position: [1079473.3391081518, -4122670.022827206, 4776013.0929442765],
                target: [1079191.1746377165, -4122902.4174618595, 4775849.459373735],
                roll: 0.0,
            },
            Key {
                position: [1079386.1147647602, -4122729.907558025, 4775952.610599605],
                target: [1079103.9505556556, -4122962.3019627663, 4775788.977168463],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [1079311, -4122683, 4775964],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1079378, -4122807, 4775825],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1079522, -4122764, 4775862],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Tree,
                at: [1079272, -4122796, 4775846],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1079403, -4122666, 4775976],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1079416, -4122723, 4775912],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1079309, -4122722, 4775921],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [1079329, -4122804, 4775832],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [1079453, -4122679, 4775958],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [1079366, -4122739, 4775898],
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
                position: [562450.8206551578, 4514753.069354487, 4511814.135791964],
                target: [560849.9656938926, 4514795.974891931, 4511857.013399526],
                roll: 0.0,
            },
            Key {
                position: [561554.2110018032, 4514808.305176843, 4511869.335657889],
                target: [559953.3672341397, 4514851.210017141, 4511912.212568758],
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
                position: [830447.7978318556, -3590710.993737236, 5245539.304187207],
                target: [830274.5697352291, -3590352.1504945974, 5245504.324854],
                roll: 0.0,
            },
            Key {
                position: [830326.538164217, -3590459.8034673887, 5245514.818653962],
                target: [830153.3100675906, -3590100.96022475, 5245479.839320755],
                roll: 0.0,
            },
            Key {
                position: [830084.01882894, -3589957.4229276944, 5245465.847587471],
                target: [829910.7907323135, -3589598.5796850557, 5245430.868254264],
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
                position: [1293340.9307727139, -3310076.5314250886, 5332997.238831481],
                target: [1293732.239737741, -3310067.348639041, 5332914.819353627],
                roll: 0.0,
            },
            Key {
                position: [1293536.5852552275, -3310071.940032065, 5332956.029092554],
                target: [1293927.8942202546, -3310062.7572460175, 5332873.6096147],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1293393, -3310120, 5333061],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1293425, -3310071, 5333054],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1293443, -3310140, 5332985],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1293494, -3310022, 5333004],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [1293528, -3310139, 5332998],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1293386, -3310051, 5332947],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1293414, -3310036, 5332964],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1293449, -3310083, 5332930],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [1293506, -3310041, 5332933],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1293381, -3310137, 5332966],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [1293479, -3310030, 5333026],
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
                position: [2860037.748242774, -3392478.334853061, 4616522.741998596],
                target: [2860319.602312097, -3392216.3170407075, 4616631.85180391],
                roll: 0.0,
            },
            Key {
                position: [2860178.675277435, -3392347.325946884, 4616577.296901253],
                target: [2860460.529346758, -3392085.3081345307, 4616686.406706567],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2860098, -3392496, 4616589],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2860088, -3392449, 4616615],
                face: [0, 0, -1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2860163, -3392458, 4616544],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2860116, -3392347, 4616616],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [2860221, -3392413, 4616597],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [2860048, -3392431, 4616505],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [2860059, -3392394, 4616533],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [2860127, -3392394, 4616511],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [2860128, -3392350, 4616548],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [2860126, -3392471, 4616505],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [2860102, -3392382, 4616618],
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
                position: [-965451.1673375801, 1416572.438527966, 6221474.5480218595],
                target: [-964784.6782446105, 1416665.0524720687, 6221881.301167944],
                roll: 0.0,
            },
            Key {
                position: [-965314.7935211168, 1416591.096409168, 6221556.491966174],
                target: [-964784.6782446105, 1416665.0524720687, 6221881.301167944],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [-964573, 1416750, 6222075],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-964592, 1416669, 6222081],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-964528, 1416680, 6222128],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-964509, 1416741, 6222123],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-965025, 1416647, 6221665],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-965053, 1416575, 6221665],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-965006, 1416619, 6221678],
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
                position: [2105574.506272363, -3108538.6706632297, 5184154.231248116],
                target: [2106105.420673412, -3107952.96862193, 5184277.450636106],
                roll: 0.0,
            },
            Key {
                position: [2105680.331609411, -3108421.00107784, 5184177.993671913],
                target: [2106211.2458435455, -3107835.2992180306, 5184301.213018874],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [2105630, -3108498, 5184114],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [2105723, -3108444, 5184107],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [2105682, -3108365, 5184168],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [2105570, -3108478, 5184150],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [2105643, -3108422, 5184152],
                face: [0, 0, 1],
            },
            Place {
                stamp: Stamp::Moss,
                at: [2105689, -3108321, 5184190],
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
                position: [2105574.5062723635, -3108538.67066323, 5184154.231248117],
                target: [2104809.5058615846, -3100572.8775029667, 5176360.615707332],
                roll: 0.0,
            },
            Key {
                position: [2105357.0804920048, -3109394.512658023, 5185169.030001557],
                target: [2087617.2055959906, -3076411.821537987, 5135614.081580194],
                roll: 0.0,
            },
            Key {
                position: [2100407.283485328, -3130331.0015956056, 5210185.083658344],
                target: [2001263.46236373, -2976020.875697714, 4958572.888033543],
                roll: 0.0,
            },
            Key {
                position: [2032491.519476609, -3530219.639955426, 5701772.080953674],
                target: [1594536.924013713, -2763629.223258667, 4467816.649643362],
                roll: 0.0,
            },
            Key {
                position: [2469832.179376898, -11178055.287776712, 16001794.801856376],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
