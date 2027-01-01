//! The Material table packed for the GPU: what the shaders shade from.
//!
//! One record per id, found by indexing with the id, so a Voxel's Material is one load away.
//! Ids the table does not define are all zeros, which the shader reads (by `defined`, below) as
//! "unknown": magenta, and no light. A record is four `vec4<f32>`:
//!
//! | vec4 | x, y, z                         | w                |
//! |------|---------------------------------|------------------|
//! | 0    | base colour (linear RGB)        | roughness        |
//! | 1    | noise scale (Voxels), hue jitter (radians), value jitter | metalness |
//! | 2    | emitted light: colour times intensity | transmission (#402) |
//! | 3    | transparency, IOR, `defined` (0 if the table lacks the id, 1 if it has it, 2 if it is `waterlogged` too, #531) | `smooth` (1 if the surface is shaded with smooth computed normals: every Natural Material, #202; Building and Light ones keep their face normals) |
//!
//! The ids are 16 bits, so the table is at most 64 Ki records of 64 bytes. Hardness, density and
//! the Fluid kind are for the simulation, not the shaders, so they are not here. Keep the layout
//! in step with `materials` in `common.wgsl`: the shaders read roughness and metalness through its
//! `roughness()` and `metalness()` accessors (#404).

use brick_store::{FarBricks, Material, mix};
use materials::{Category, MaterialTable};

/// `vec4<f32>`s per Material record.
pub const RECORD_VEC4S: usize = 4;

/// The third number of a Material's fourth `vec4`: 1, 2 for one that stands in water, 3 for one
/// of the ground cover (grass, flowers and the like).
fn defined_as(id: u16, waterlogged: bool) -> f32 {
    if waterlogged {
        2.0
    } else if planet_gen::planet::COVER_MATERIALS.contains(&Material(id)) {
        3.0
    } else {
        1.0
    }
}

/// The records for `table`: `max id + 1` of them, or one empty one if it defines nothing.
pub fn pack(table: &MaterialTable) -> Vec<[f32; 4]> {
    let records = table.defs().last().map_or(1, |d| usize::from(d.id) + 1);
    let mut packed = vec![[0.0; 4]; records * RECORD_VEC4S];
    for d in table.defs() {
        let [r, g, b] = d.colour;
        let [er, eg, eb] = d.emissive.map(|c| c * d.emissive_intensity);
        packed[usize::from(d.id) * RECORD_VEC4S..][..RECORD_VEC4S].copy_from_slice(&[
            [r, g, b, d.shaded_roughness()],
            [
                d.noise_scale,
                d.hue_jitter.to_radians(),
                d.value_jitter,
                d.metalness,
            ],
            [er, eg, eb, d.transmission],
            [
                d.transparency,
                d.ior,
                // Defined, 2 for a Material that stands in water (`is_waterlogged` in
                // water.wgsl) and 3 for one of the ground cover (`is_ground_cover` in sun.wgsl).
                defined_as(d.id, d.waterlogged),
                // Only Natural Materials (the ground, rock, crystals) are shaded smooth. Built
                // ones keep their face normals (a wall is flat, its edges are meant to be hard),
                // and so do Lights (the lamps; lava is Natural). A Piece that a player places is
                // made of ordinary Voxels, so one of a Natural Material (wood) is smoothed too.
                f32::from(d.category == Category::Natural),
            ],
        ]);
    }
    packed
}

/// Throwaway (#791): [`pack`], and after it a record for each mix ([`brick_store::mix`]) when
/// the far bricks `far` hold them: without, the table is as it was.
pub fn pack_for(table: &MaterialTable, far: FarBricks) -> Vec<[f32; 4]> {
    let mut packed = pack(table);
    if !far.mix {
        return packed;
    }
    packed.resize(usize::from(mix::END) * RECORD_VEC4S, [0.0; 4]);
    for id in mix::BASE..mix::END {
        let (a, b, quarters) = mix::parts(Material(id)).expect("a mix");
        let at = |m: Material| usize::from(m.0) * RECORD_VEC4S;
        // A table that lacks one of the two leaves the mix unknown, as that one is.
        let defined = |m: Material| table.defs().iter().any(|d| d.id == m.0);
        if !defined(a) || !defined(b) {
            continue;
        }
        let w = f32::from(quarters) / 4.0;
        let of = |row: usize| -> [f32; 4] {
            std::array::from_fn(|k| packed[at(a) + row][k] * (1.0 - w) + packed[at(b) + row][k] * w)
        };
        // Colour and roughness, noise and metalness: averaged in linear light, as stored.
        let (colour, noise) = (of(0), of(1));
        let transmission = of(2)[3];
        // Ground with water in it stays opaque.
        let ior = packed[at(a) + 3][1];
        packed[usize::from(id) * RECORD_VEC4S..][..RECORD_VEC4S].copy_from_slice(&[
            colour,
            noise,
            [0.0, 0.0, 0.0, transmission],
            [0.0, ior, 1.0, 1.0],
        ]);
    }
    packed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(packed: &[[f32; 4]], id: u16) -> &[[f32; 4]] {
        &packed[usize::from(id) * RECORD_VEC4S..][..RECORD_VEC4S]
    }

    #[test]
    fn a_record_holds_the_materials_numbers_at_its_id() {
        let table = MaterialTable::built_in();
        let packed = pack(table);
        let lava = table.by_name("lava").unwrap();
        let r = record(&packed, lava.id);
        assert_eq!(
            r[0],
            [
                lava.colour[0],
                lava.colour[1],
                lava.colour[2],
                lava.roughness
            ]
        );
        assert_eq!(r[1][0], lava.noise_scale);
        assert!((r[1][1] - lava.hue_jitter.to_radians()).abs() < 1e-6);
        assert_eq!(r[1][2], lava.value_jitter);
        // Emitted light is colour times intensity; transmission is record 2's w.
        assert_eq!(r[2][0], lava.emissive[0] * lava.emissive_intensity);
        assert_eq!(r[2][3], lava.transmission);
        // Lava is Natural, so smooth.
        assert_eq!(r[3], [lava.transparency, lava.ior, 1.0, 1.0]);
    }

    #[test]
    fn every_material_packs_its_transmission_into_record_two_w() {
        let table = MaterialTable::built_in();
        let packed = pack(table);
        for d in table.defs() {
            let r = record(&packed, d.id);
            assert_eq!(r.len(), RECORD_VEC4S);
            assert_eq!(r[2][3], d.transmission, "{}", d.name);
        }
        let leaves = table.by_name("leaves").unwrap();
        assert!(record(&packed, leaves.id)[2][3] > 0.0);
        let rock = table.by_name("rock").unwrap();
        assert_eq!(record(&packed, rock.id)[2][3], 0.0);
    }

    #[test]
    fn a_waterlogged_material_packs_2_as_its_defined_number() {
        let table = MaterialTable::built_in();
        let packed = pack(table);
        for d in table.defs() {
            let cover = planet_gen::planet::COVER_MATERIALS.contains(&Material(d.id));
            let want = if d.waterlogged {
                2.0
            } else if cover {
                3.0
            } else {
                1.0
            };
            assert_eq!(record(&packed, d.id)[3][2], want, "{}", d.name);
        }
        let seagrass = table.by_name("seagrass").unwrap();
        assert_eq!(record(&packed, seagrass.id)[3][2], 2.0);
    }

    #[test]
    fn only_natural_materials_are_shaded_smooth() {
        let table = MaterialTable::built_in();
        let packed = pack(table);
        for d in table.defs() {
            let smooth = record(&packed, d.id)[3][3];
            assert_eq!(
                smooth,
                f32::from(d.category == Category::Natural),
                "{}",
                d.name
            );
        }
        assert!(
            table
                .defs()
                .iter()
                .any(|d| record(&packed, d.id)[3][3] == 0.0)
        );
        assert!(
            table
                .defs()
                .iter()
                .any(|d| record(&packed, d.id)[3][3] == 1.0)
        );
    }

    #[test]
    fn roughness_and_metalness_are_what_the_shader_reads() {
        let table = MaterialTable::built_in();
        let packed = pack(table);
        for name in ["obsidian", "ice", "crystal", "marble", "mud", "granite"] {
            let d = table.by_name(name).unwrap();
            assert_eq!(record(&packed, d.id)[0][3], d.roughness, "{name}");
            assert_eq!(record(&packed, d.id)[1][3], d.metalness, "{name}");
        }
        for name in ["iron", "steel", "copper"] {
            let d = table.by_name(name).unwrap();
            assert_eq!(record(&packed, d.id)[1][3], 1.0, "{name}");
        }
        // Glass is stored smooth and drawn matte while it is opaque.
        let glass = table.by_name("clear glass").unwrap();
        assert_eq!(glass.roughness, 0.02);
        assert_eq!(record(&packed, glass.id)[0][3], 1.0);
    }

    #[test]
    fn only_the_polished_things_have_a_lobe() {
        // `specular_fade` of specular.wgsl is above 0 for a metal and for a roughness below 0.6
        // (#472). Water has its own reflection (ADR 0014).
        let table = MaterialTable::built_in();
        let packed = pack(table);
        let shining: Vec<&str> = table
            .defs()
            .iter()
            .filter(|d| d.name != "water")
            .filter(|d| record(&packed, d.id)[1][3] > 0.0 || record(&packed, d.id)[0][3] < 0.6)
            .map(|d| d.name.as_str())
            .collect();
        assert_eq!(
            shining,
            [
                "obsidian",
                "ice",
                "crystal",
                "mud",
                "marble",
                "iron",
                "steel",
                "copper",
                "crystal blue",
                "crystal cyan",
                "crystal green",
                "crystal magenta",
                "crystal red",
                "crystal amber",
                "crystal white",
                "crystal violet",
                "packed ice",
                // The Glaciers' ice 1.2 m in (#418), as smooth as the ices above it.
                "blue ice",
            ]
        );
    }

    #[test]
    fn rock_is_the_colour_the_hardcoded_shader_gave_it() {
        let packed = pack(MaterialTable::built_in());
        assert_eq!(record(&packed, 1)[0][..3], [0.315, 0.3, 0.276]);
        assert_eq!(record(&packed, 2)[0][..3], [0.226, 0.245, 0.126]);
    }

    #[test]
    fn ids_the_table_does_not_define_are_all_zeros_so_they_read_as_unknown() {
        // The shipped table starts at 1, so 0 is a gap below its Materials.
        assert!(MaterialTable::built_in().get(Material(0)).is_none());
        let packed = pack(MaterialTable::built_in());
        assert!(record(&packed, 0).iter().all(|v| *v == [0.0; 4]));
    }

    #[test]
    fn the_table_ends_at_the_highest_id() {
        let table = MaterialTable::built_in();
        let highest = table.defs().last().unwrap().id;
        assert_eq!(pack(table).len(), (usize::from(highest) + 1) * RECORD_VEC4S);
    }

    #[test]
    fn mixes_are_added_only_when_they_are_on_and_average_their_two() {
        let table = MaterialTable::built_in();
        let plain = pack(table);
        assert_eq!(pack_for(table, FarBricks::default()), plain);
        let far = FarBricks {
            mix: true,
            canopy: false,
            cover: false,
            trunks: Default::default(),
        };
        let packed = pack_for(table, far);
        assert_eq!(packed.len(), usize::from(mix::END) * RECORD_VEC4S);
        assert_eq!(packed[..plain.len()], plain[..]);
        for id in mix::BASE..mix::END {
            let (a, b, q) = mix::parts(Material(id)).unwrap();
            let r = record(&packed, id);
            assert_eq!(r[3][2], 1.0, "mix {id}: {a:?} and {b:?} are in the table");
            assert_eq!(r[2][..3], [0.0; 3], "no mix gives light");
            let w = f32::from(q) / 4.0;
            let (first, second) = (record(&packed, a.0)[0], record(&packed, b.0)[0]);
            for ((got, x), y) in r[0].iter().zip(first).zip(second).take(3) {
                let want = x * (1.0 - w) + y * w;
                assert!((got - want).abs() < 1e-6, "mix {id}");
            }
        }
    }
}
