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
                position: [-5993683.832101551, -165231.85356249037, -2242451.9051166647],
                target: [-5993524.940940732, -165231.33733983288, -2242819.5371780084],
                roll: 0.0,
            },
            Key {
                position: [-5993618.116094031, -165231.20113756147, -2242555.4422194203],
                target: [-5993459.22506459, -165230.68491490406, -2242923.073929627],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Tree,
                at: [-5993577, -165150, -2242561],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-5993537, -165330, -2242632],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-5993614, -165391, -2242511],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Tree,
                at: [-5993501, -165240, -2242683],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-5993621, -165201, -2242492],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-5993596, -165271, -2242536],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-5993555, -165190, -2242596],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-5993519, -165290, -2242657],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-5993588, -165210, -2242544],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-5993567, -165250, -2242579],
                face: [-1, 0, 0],
            },
        ],
        cave: None,
    },
    Shot {
        name: "canyon with haze",
        subject: "a gully with walls of slope and strata: aerial perspective down a long view, the sky seen as a strip, haze in the valley",
        keys: &[
            Key {
                position: [4351402.731017401, -4709790.423161655, -23081.241166135747],
                target: [4350173.168544646, -4710817.344175043, -23086.273791675092],
                roll: 0.0,
            },
            Key {
                position: [4350727.7079817355, -4710386.044685992, -23084.160124902864],
                target: [4349498.153756915, -4711412.958080322, -23089.192713103537],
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
                position: [-6025561.981756435, 1491344.2490641444, -1587883.9492070125],
                target: [-6025323.023877346, 1491125.968248825, -1588119.007960699],
                roll: 0.0,
            },
            Key {
                position: [-6025394.711241072, 1491191.4524934208, -1588048.4903345932],
                target: [-6025155.753361983, 1490973.1716781014, -1588283.5490882797],
                roll: 0.0,
            },
            Key {
                position: [-6025060.1702103475, 1490885.8593519735, -1588377.5725897541],
                target: [-6024821.212331259, 1490667.5785366541, -1588612.6313434406],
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
                position: [-6051117.75250568, 866140.1139984996, -1942098.3119107753],
                target: [-6051359.773135824, 866058.0190835241, -1941790.6002933157],
                roll: 0.0,
            },
            Key {
                position: [-6051238.762820752, 866099.0665410119, -1941944.4561020455],
                target: [-6051480.783450897, 866016.9716260365, -1941636.744484586],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-6051213, 866148, -1942110],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-6051224, 866184, -1942051],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-6051223, 866071, -1942052],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-6051212, 866169, -1941967],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Cyan),
                at: [-6051289, 866079, -1941989],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [-6051100, 866126, -1942054],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [-6051140, 866139, -1942006],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [-6051160, 866081, -1942005],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Violet),
                at: [-6051181, 866110, -1941945],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [-6051169, 866075, -1942073],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::White),
                at: [-6051228, 866176, -1941975],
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
                position: [-5891185.948201612, 1458580.256553098, -2078227.6109299317],
                target: [-5891427.991497918, 1458418.2232600013, -2077953.457223699],
                roll: 0.0,
            },
            Key {
                position: [-5891306.969849765, 1458499.2399065497, -2078090.5340768152],
                target: [-5891549.013146072, 1458337.2066134529, -2077816.3803705825],
                roll: 0.0,
            },
        ],
        frames: 120,
        places: &[
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-5891284, 1458585, -2078230],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-5891291, 1458592, -2078167],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-5891290, 1458499, -2078206],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-5891281, 1458573, -2078094],
                face: [0, -1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Magenta),
                at: [-5891360, 1458491, -2078147],
                face: [1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [-5891181, 1458548, -2078175],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [-5891211, 1458554, -2078137],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [-5891247, 1458484, -2078129],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Amber),
                at: [-5891251, 1458510, -2078086],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [-5891236, 1458509, -2078222],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Crystal(Hue::Red),
                at: [-5891286, 1458583, -2078116],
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
                position: [-2608346.3419679427, 3912420.2682187324, -4354124.599272191],
                target: [-2608709.0433234246, 3912697.2467192467, -4354969.996570517],
                roll: 0.0,
            },
            Key {
                position: [-2608445.9550081375, 3912497.3841026127, -4354355.841189087],
                target: [-2608709.0433234246, 3912697.2467192467, -4354969.996570517],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Moss,
                at: [-2608748, 3912729, -4355058],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-2608700, 3912731, -4355045],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-2608776, 3912793, -4355219],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-2608853, 3912795, -4355251],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-2608654, 3912621, -4354773],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Fern,
                at: [-2608562, 3912620, -4354727],
                face: [0, 1, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-2608650, 3912649, -4354834],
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
                position: [-5611293.6161483275, 456437.08700585464, -3049160.0847413763],
                target: [-5611012.4463645695, 455950.3185198057, -3049729.382548935],
                roll: 0.0,
            },
            Key {
                position: [-5611232.670119117, 456339.34963071585, -3049271.3843774125],
                target: [-5610951.500420456, 455852.58129650034, -3049840.6820056485],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[
            Place {
                stamp: Stamp::Flowers,
                at: [-5611227, 456430, -3049206],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-5611247, 456326, -3049183],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Flowers,
                at: [-5611194, 456297, -3049273],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-5611260, 456387, -3049157],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-5611227, 456402, -3049210],
                face: [-1, 0, 0],
            },
            Place {
                stamp: Stamp::Moss,
                at: [-5611189, 456248, -3049285],
                face: [-1, 0, 0],
            },
        ],
        cave: None,
    },
    Shot {
        name: "pull-out to the Planet",
        subject: "the Zoom's far end: aerial perspective at every scale, the atmosphere's edge, the Planet as a disc",
        keys: &[
            Key {
                position: [-5611293.6161483275, 456437.08700585464, -3049160.0847413763],
                target: [-5600788.518295613, 453266.8685135278, -3047056.1849889862],
                roll: 0.0,
            },
            Key {
                position: [-5612621.976804358, 456647.43481764704, -3049132.3761581145],
                target: [-5556929.157994679, 449819.21818521246, -3022451.7885089023],
                roll: 0.0,
            },
            Key {
                position: [-5645217.790318138, 461753.95507706795, -3048855.9847419257],
                target: [-5370623.770141784, 437086.7652534212, -2903985.222414503],
                roll: 0.0,
            },
            Key {
                position: [-6275020.451369827, 556459.3280339318, -3072536.155039296],
                target: [-4915371.531061678, 434078.2421541466, -2409561.4267273755],
                roll: 0.0,
            },
            Key {
                position: [-18790745.188280307, 2183179.0548465387, -5413805.52020979],
                target: [0.0, 0.0, 0.0],
                roll: 0.0,
            },
        ],
        frames: 181,
        places: &[],
        cave: None,
    },
];
