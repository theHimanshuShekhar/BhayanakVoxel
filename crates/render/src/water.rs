//! How much the water does, by machine (`docs/water.md`, "Scaling"; ADR 0014).
//!
//! A [`WaterTier`] holds the choices that scale with the machine, as [`crate::CloudTier`] does,
//! with a floor and a ceiling and none between them. Ticket 3a has one knob: the see-through
//! depth D, which is also how far under the surface of the water the bed is made and drawn.
//! Ticket 2 extends it with the wave layers and the reflection mode, and ticket 3b reads the
//! reflection mode for its traced ray (until then every machine reflects the sky). #487 adds the
//! size of the sky table that reflections read the clouds from, which is the one knob with a size
//! between the two ends (a mid machine's).
//!
//! What is drawn depends on the tier (the bed to D is made and drawn, the rest of the deep sea is
//! not), so every run that is hashed pins one: the stepped streaming run, its hash, the selection
//! tests and the goldens.

use crate::cloud_cache::MachineClass;

/// The side of the tile, in metres, that every wave layer and the river's detail repeat in: the
/// shaders read a hit's level-0 Voxel modulo this many Voxels (`WATER_TILE_VOXELS` in
/// `water.wgsl`, 1024), so the pattern has no seam and the f32 position is never used
/// (`docs/water.md`, "Wave time and coordinates").
pub const WAVE_TILE_M: f64 = 51.2;

/// How much slower than deep water's dispersion `sqrt(g k)` the layers move: the stylised look.
pub const WAVE_SPEED_SCALE: f64 = 0.6;

/// One layer of the fixed bank of waves. It has a fixed direction (the whole numbers of cycles
/// across the tile along the two axes of the water's frame, so it is a direction and a wavelength
/// at once) and a temporal frequency of `per_period` cycles in [`crate::WATER_PERIOD`]: whole numbers
/// both, so a layer is back at its phase at the wrap of the time and at the edge of the tile. The
/// wind never changes either: it only weights the layers (`docs/water.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaveLayer {
    pub cycles: [i32; 2],
    pub per_period: u32,
}

/// The bank, in the order the tiers take it (the floor the first 4: spread over the wavelengths).
/// `WAVES` in `water.wgsl` has the same numbers; a test reads the shader's text and holds them
/// equal.
pub const WAVE_BANK: [WaveLayer; 8] = [
    WaveLayer {
        cycles: [2, 1],
        per_period: 642,
    },
    WaveLayer {
        cycles: [5, 4],
        per_period: 1086,
    },
    WaveLayer {
        cycles: [-1, 3],
        per_period: 763,
    },
    WaveLayer {
        cycles: [8, -13],
        per_period: 1677,
    },
    WaveLayer {
        cycles: [4, -2],
        per_period: 908,
    },
    WaveLayer {
        cycles: [-7, 5],
        per_period: 1259,
    },
    WaveLayer {
        cycles: [11, 3],
        per_period: 1449,
    },
    WaveLayer {
        cycles: [-17, 12],
        per_period: 1958,
    },
];

/// How the water's reflection is found (`docs/water.md`, "Reflections").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reflection {
    /// The reflected direction reads the sky tables: no ray (the floor, and every machine until
    /// ticket 3b).
    Sky,
    /// One traced mirror ray a water pixel, its hit lit from the radiance cache (ticket 3b builds
    /// it; until then the ceiling reads the sky too).
    Traced,
}

/// What the water does on this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaterTier {
    /// The see-through depth D, in metres: the bed within this far under the surface of the sea, a
    /// lake or a river is made and drawn, and the straight-on ray of the water reads no deeper.
    pub depth_m: u32,
    /// How many layers of [`WAVE_BANK`] the surface has: the first this many.
    pub wave_layers: u32,
    /// How the reflection is found.
    pub reflection: Reflection,
    /// The sky table that a reflection reads the clouds from (#487), as azimuth by elevation. At
    /// [`crate::atmosphere::GROUND_SKY_SIZE`], the floor, it is the views' own sun-free table (half
    /// the azimuths, mirrored), and nothing more is made. Any other size is a table of its own, all
    /// the way round in azimuth, filled each frame with clouds in it at one march a texel.
    pub mirror_sky: (u32, u32),
}

impl WaterTier {
    /// The floor (`docs/water.md`, "Scaling"): 2 m. Goldens and tests pin it unless they are about
    /// the ceiling.
    pub const FLOOR: WaterTier = WaterTier {
        depth_m: 2,
        wave_layers: 4,
        reflection: Reflection::Sky,
        mirror_sky: crate::atmosphere::GROUND_SKY_SIZE,
    };

    /// The most: 8 m, on the 4090.
    pub const CEILING: WaterTier = WaterTier {
        depth_m: 8,
        wave_layers: 8,
        reflection: Reflection::Traced,
        mirror_sky: (512, 128),
    };

    /// The tier for a machine: the floor on the low end, and the ceiling elsewhere, as
    /// [`crate::CloudTier::for_machine`] says it (the low-end profile, a profile that holds ray
    /// queries off, or an adapter that has none are the floor). Between them only the mirror's sky
    /// table has a size of its own: a machine that is not big ([`MachineClass::Mid`]) has half the
    /// ceiling's on each side.
    pub fn for_machine(profile: &machine::Profile, adapter_ray_queries: bool) -> WaterTier {
        match MachineClass::of(profile, adapter_ray_queries) {
            MachineClass::Floor => Self::FLOOR,
            MachineClass::Mid => WaterTier {
                mirror_sky: (256, 64),
                ..Self::CEILING
            },
            MachineClass::Big => Self::CEILING,
        }
    }

    /// D in metres, as a number for the generator (`Planet::with_water_reach`).
    pub fn depth(&self) -> f64 {
        f64::from(self.depth_m)
    }
}

impl Default for WaterTier {
    fn default() -> Self {
        Self::FLOOR
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn big() -> machine::Profile {
        machine::Profile {
            threads: 16,
            memory: 32 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        }
    }

    #[test]
    fn the_floor_is_2_m_and_the_ceiling_8_m() {
        assert_eq!(WaterTier::FLOOR.depth_m, 2);
        assert_eq!(WaterTier::CEILING.depth_m, 8);
        assert_eq!(WaterTier::default(), WaterTier::FLOOR);
        assert_eq!(WaterTier::FLOOR.depth(), 2.0);
        assert_eq!(WaterTier::CEILING.depth(), 8.0);
    }

    #[test]
    fn the_floor_has_the_fewest_wave_layers_and_the_skys_reflection_and_the_ceiling_more_and_a_traced_ray()
     {
        assert_eq!(WaterTier::FLOOR.wave_layers, 4);
        assert_eq!(WaterTier::CEILING.wave_layers, 8);
        assert_eq!(WaterTier::FLOOR.reflection, Reflection::Sky);
        assert_eq!(WaterTier::CEILING.reflection, Reflection::Traced);
        // The bank has the layers the ceiling asks for, and the floor's are among them.
        assert!(WaterTier::CEILING.wave_layers as usize <= WAVE_BANK.len());
        const { assert!(WaterTier::FLOOR.wave_layers <= WaterTier::CEILING.wave_layers) };
    }

    #[test]
    fn for_machine_gives_the_floors_layers_and_reflection_at_the_floor_and_the_ceilings_at_the_ceiling()
     {
        let at_floor = WaterTier::for_machine(&machine::Profile::LOW_END, true);
        assert_eq!(
            (at_floor.wave_layers, at_floor.reflection),
            (4, Reflection::Sky)
        );
        let at_ceiling = WaterTier::for_machine(&big(), true);
        assert_eq!(
            (at_ceiling.wave_layers, at_ceiling.reflection),
            (8, Reflection::Traced)
        );
        // No ray queries on the adapter: no traced reflection, whatever the threads.
        assert_eq!(
            WaterTier::for_machine(&big(), false).reflection,
            Reflection::Sky
        );
    }

    #[test]
    fn every_layer_has_a_whole_number_of_cycles_in_the_tile_and_in_the_period() {
        // The seam tests of docs/water.md, "Wave time and coordinates": a wave vector of whole
        // numbers of cycles across the tile, and a whole number of cycles in P.
        for layer in WAVE_BANK {
            assert!(layer.cycles != [0, 0]);
            assert!(layer.per_period > 0);
        }
        // Distinct directions, so that no two layers are one wave.
        for (i, a) in WAVE_BANK.iter().enumerate() {
            for b in &WAVE_BANK[i + 1..] {
                assert_ne!(a.cycles, b.cycles);
            }
        }
    }

    #[test]
    fn a_layers_speed_follows_deep_water_over_the_tile() {
        // omega = SPEED_SCALE * sqrt(g k), rounded to a whole number of cycles in P: the speed is
        // what the stylised look wants within one cycle in P of that.
        for layer in WAVE_BANK {
            let [nx, ny] = layer.cycles.map(f64::from);
            let k = std::f64::consts::TAU * nx.hypot(ny) / WAVE_TILE_M;
            let want =
                WAVE_SPEED_SCALE * (9.81 * k).sqrt() * crate::WATER_PERIOD / std::f64::consts::TAU;
            assert!(
                (f64::from(layer.per_period) - want).abs() <= 0.5,
                "{layer:?}: {want}"
            );
        }
    }

    #[test]
    fn the_low_end_and_a_machine_without_ray_queries_are_at_the_floor() {
        assert_eq!(
            WaterTier::for_machine(&machine::Profile::LOW_END, true),
            WaterTier::FLOOR
        );
        assert_eq!(
            WaterTier::for_machine(&big().limited_to(machine::Profile::LOW_END), true),
            WaterTier::FLOOR
        );
        assert_eq!(
            WaterTier::for_machine(
                &machine::Profile {
                    ray_queries: false,
                    ..big()
                },
                true
            ),
            WaterTier::FLOOR
        );
        assert_eq!(WaterTier::for_machine(&big(), false), WaterTier::FLOOR);
    }

    #[test]
    fn a_big_machine_with_ray_queries_is_at_the_ceiling() {
        assert_eq!(WaterTier::for_machine(&big(), true), WaterTier::CEILING);
    }

    #[test]
    fn the_mirrors_sky_table_is_the_views_at_the_floor_and_grows_with_the_machine() {
        let floor = WaterTier::for_machine(&machine::Profile::LOW_END, true).mirror_sky;
        assert_eq!(floor, crate::atmosphere::GROUND_SKY_SIZE);
        let mid = WaterTier::for_machine(
            &machine::Profile {
                threads: 8,
                memory: 16 * machine::GIB,
                ..big()
            },
            true,
        );
        assert_eq!(mid.mirror_sky, (256, 64));
        assert_eq!(
            mid,
            WaterTier {
                mirror_sky: mid.mirror_sky,
                ..WaterTier::CEILING
            }
        );
        let ceiling = WaterTier::for_machine(&big(), true).mirror_sky;
        assert_eq!(ceiling, (512, 128));
        // All the way round, so each side of the table is at least as fine as the floor's half.
        for size in [mid.mirror_sky, ceiling] {
            assert!(size.0 >= 2 * floor.0 && size.1 >= floor.1);
        }
    }

    #[test]
    fn the_tier_follows_the_clouds_tier_at_both_ends() {
        use crate::CloudTier;
        for (profile, rq) in [
            (machine::Profile::LOW_END, true),
            (big(), false),
            (big(), true),
        ] {
            assert_eq!(
                WaterTier::for_machine(&profile, rq) == WaterTier::CEILING,
                CloudTier::for_machine(&profile, rq) == CloudTier::CEILING
            );
        }
    }
}
