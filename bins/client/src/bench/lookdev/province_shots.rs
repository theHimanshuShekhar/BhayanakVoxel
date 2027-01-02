//! The Province places of the shot list (#420), one for each Province kind. Written by
//! `cargo run --release -p planet-gen --example province_places`; do not edit by hand.

use super::{Key, Shot};

/// The `GENERATOR_VERSION` the places were found on.
pub const PROVINCES_RECORDED_FOR: u32 = 46;

/// In the order of `ProvinceKind::ALL`.
pub const PROVINCE_SHOTS: [Shot; 8] = [
    Shot {
        name: "province alpine valley",
        subject: "an alpine valley: a river floor between high walls, the peaks behind",
        keys: &[
            Key {
                position: [686516.288867018, 1679827.215897661, -862736.9138446242],
                target: [673922.0532795199, 1688660.2817000141, -838144.0608662715],
                roll: 0.0,
            },
            Key {
                position: [686084.4046227861, 1680468.0416390481, -861818.8624469563],
                target: [673490.169035288, 1689301.1074414013, -837226.0094686036],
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
                position: [-1799866.624598714, 483413.73624746077, 755352.671303732],
                target: [-1788431.9458381198, 476661.70192819944, 772563.18654245],
                roll: 0.0,
            },
            Key {
                position: [-1799486.336285309, 483101.8468643947, 756447.2515024466],
                target: [-1788051.6575247147, 476349.8125451334, 773657.7667411646],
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
                position: [-619082.169480273, -122896.93907605475, -1904195.4008418992],
                target: [-636712.7594742584, -122219.58912237054, -1893700.3740636671],
                roll: 0.0,
            },
            Key {
                position: [-620221.7323011425, -122872.72062455732, -1903820.1541978116],
                target: [-637852.3222951279, -122195.3706708731, -1893325.1274195795],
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
                position: [-836414.909810755, 1509344.0310346177, 1056306.3225288752],
                target: [-848628.8998681299, 1507203.4161944434, 1033985.2680612629],
                roll: 0.0,
            },
            Key {
                position: [-837185.7874142724, 1509535.1419328584, 1055406.7535515483],
                target: [-849399.7774716472, 1507394.527092684, 1033085.699083936],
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
                target: [960239.6070782631, 1676163.441575055, -527445.9729992677],
                roll: 0.0,
            },
            Key {
                position: [990508.1750233044, 1658932.753982105, -526471.0699426066],
                target: [959196.1436569889, 1676755.128421291, -527478.9997225998],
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
                position: [308171.71624434844, -1161373.3973044646, -1630609.6639627973],
                target: [303527.1758742989, -1142764.359506077, -1636917.3332105014],
                roll: 0.0,
            },
            Key {
                position: [307940.30221606616, -1160432.1273392853, -1631317.094807591],
                target: [303295.7618460166, -1141823.0895408976, -1637624.7640552951],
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
                position: [-1196489.3158816749, 1609666.5325910829, 145911.79388825255],
                target: [-1203953.0415392783, 1593405.7995542032, 118936.68695332589],
                roll: 0.0,
            },
            Key {
                position: [-1197024.046433372, 1609354.7521964319, 144883.75876113243],
                target: [-1204487.7720909754, 1593094.0191595522, 117908.65182620575],
                roll: 0.0,
            },
        ],
        frames: 90,
        places: &[],
        cave: None,
    },
];
