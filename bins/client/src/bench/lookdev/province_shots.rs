//! The Province places of the shot list (#420), one for each Province kind. Written by
//! `cargo run --release -p planet-gen --example province_places`; do not edit by hand.

use super::{Key, Shot};

/// The `GENERATOR_VERSION` the places were found on.
pub const PROVINCES_RECORDED_FOR: u32 = 40;

/// In the order of `ProvinceKind::ALL`.
pub const PROVINCE_SHOTS: [Shot; 8] = [
    Shot {
        name: "province alpine valley",
        subject: "an alpine valley: a river floor between high walls, the peaks behind",
        keys: &[
            Key {
                position: [686516.294149243, 1679827.2288226646, -862736.9204827341],
                target: [673922.0641610124, 1688660.3089659924, -838144.074399377],
                roll: 0.0,
            },
            Key {
                position: [686084.4099050112, 1680468.0545640518, -861818.8690850663],
                target: [673490.1799167806, 1689301.1347073796, -837226.0230017091],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[],
        cave: None,
    },
    Shot {
        name: "province fjord",
        subject: "a fjord: a narrow arm of the sea between steep walls",
        keys: &[
            Key {
                position: [123949.79439573358, 1658403.9964821264, 1115678.8932848764],
                target: [158169.0204661433, 1662151.4186404315, 1103193.8462828652],
                roll: 0.0,
            },
            Key {
                position: [125075.2467664176, 1658565.030459992, 1115294.9336264557],
                target: [159294.4728368273, 1662312.452618297, 1102809.8866244445],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[],
        cave: None,
    },
    Shot {
        name: "province canyon",
        subject: "canyon country: a river cut into flat-topped ground",
        keys: &[
            Key {
                position: [-1799866.614201871, 483413.7334550445, 755352.6669404736],
                target: [-1788432.0349690896, 476661.72568382503, 772563.2250450646],
                roll: 0.0,
            },
            Key {
                position: [-1799486.3258884659, 483101.84407197847, 756447.2471391882],
                target: [-1788051.7466556844, 476349.836300759, 773657.8052437792],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[],
        cave: None,
    },
    Shot {
        name: "province lowland river",
        subject: "rolling lowland: a wide river across low ground",
        keys: &[
            Key {
                position: [-619082.1649723584, -122896.9381811672, -1904195.3869762917],
                target: [-636712.7935241245, -122219.59565838004, -1893700.475334206],
                roll: 0.0,
            },
            Key {
                position: [-620221.7277932279, -122872.71972966977, -1903820.140332204],
                target: [-637852.356344994, -122195.37720688261, -1893325.2286901183],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[],
        cave: None,
    },
    Shot {
        name: "province karst",
        subject: "karst: broken ground of closely spaced hills and hollows",
        keys: &[
            Key {
                position: [-836414.9691642124, 1509344.1381402963, 1056306.3974862099],
                target: [-848628.9701378122, 1507203.5409965862, 1033985.3536791535],
                roll: 0.0,
            },
            Key {
                position: [-837185.8467677297, 1509535.249038537, 1055406.828508883],
                target: [-849399.8477413296, 1507394.651894827, 1033085.7847018266],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[],
        cave: None,
    },
    Shot {
        name: "province coastal range",
        subject: "a coastal range: mountains that stand straight out of the sea",
        keys: &[
            Key {
                position: [991551.6384445786, 1658341.067135869, -526438.0432192746],
                target: [960239.6004675699, 1676163.4300356412, -527445.9693681078],
                roll: 0.0,
            },
            Key {
                position: [990508.1750233044, 1658932.753982105, -526471.0699426066],
                target: [959196.1370462957, 1676755.1168818772, -527478.9960914399],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[],
        cave: None,
    },
    Shot {
        name: "province badlands",
        subject: "badlands: bare ground cut into many steep gullies",
        keys: &[
            Key {
                position: [308171.71316878474, -1161373.3857139207, -1630609.64768926],
                target: [303526.3755063593, -1142761.3461615446, -1636913.0168386658],
                roll: 0.0,
            },
            Key {
                position: [307940.29914050247, -1160432.1157487414, -1631317.0785340539],
                target: [303294.96147807705, -1141820.0761963653, -1637620.4476834596],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[],
        cave: None,
    },
    Shot {
        name: "province moor",
        subject: "highland moor: high, gentle ground with lakes in it",
        keys: &[
            Key {
                position: [-1196489.3192893192, 1609666.5371754707, 145911.79430381453],
                target: [-1203952.9839880094, 1593405.7233863438, 118936.68126792369],
                roll: 0.0,
            },
            Key {
                position: [-1197024.0498410163, 1609354.7567808197, 144883.7591766944],
                target: [-1204487.7145397065, 1593093.9429916928, 117908.64614080355],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[],
        cave: None,
    },
];
