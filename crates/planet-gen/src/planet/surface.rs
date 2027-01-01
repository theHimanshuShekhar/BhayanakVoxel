//! The ground under a Biome (#294, `docs/terrain.md`, "Biomes" and "The ground under a Biome"):
//! which Biome a point takes where the Biomes meet, and the Material at a depth below the ground
//! there.
//!
//! **The blend.** A point's ground is of the Biomes of the four texels whose centres surround the
//! place the shared map warp moves it to ([`Blend`], #417), each weighed by the bilinear weight
//! that the elevation has of its texel less
//! [`BLEND_FLOOR`](crate::world_map::BLEND_FLOOR) (and then scaled to sum to 1). So the weights
//! are continuous across the map, and a texel's centre, and the tenth of the cell about it, is
//! wholly its own Biome: the Biomes mix in a band across the cell and not over all of it (at most
//! 80% of a texel, 196 m of the 245 m test map, 30 m of 38 m at 100 km; the floor was a fifth
//! until #362). That is what lets the bounds decide the bricks that are not in the band: a ring
//! of bricks at a texel's centre costs what it did before the blend, and a brick in the band is
//! worked out Voxel by Voxel (`gen_cost`'s border set). The Landform settings blend with them
//! already: the detail's `rough` is the Biome's roughness baked into the texel and interpolated
//! like the elevation, so the Relief has no step at a border
//! (`the_relief_has_no_step_at_a_border`).
//!
//! A point's **column** takes one of the weighed Biomes, chosen by a smooth noise of the point's
//! place ([`Column::biome`]) against the cumulative weights: the share of a Biome among the
//! columns of a place is its weight, and the border is patches and tongues within the band (the
//! noise's cells are 819 m, 410 m, 51 m and 13 m), where the prototype's was a straight line
//! along the texels' edges. The noise is of the place and not of the depth, so a column keeps
//! its Biome from the surface to the deep rock, and the strata, their Materials and their depths,
//! are its Biome's own: the depths do not blend across the band (`docs/terrain.md`, "Built in
//! #294": blending them costs the border's bricks their shortcuts). A coarse Voxel samples the
//! same noise at the point it stands for, the cells narrower than a few Voxels left out; the two
//! coarse octaves are kept at level 11, so a coarse border is a band of both Biomes and not only
//! the line where the weights are even.
//!
//! **The wide ragged band** (#362, `docs/terrain.md`, "Built in #362"). That blend is one texel
//! wide at most, 30 m on the game's map, so from 500 m the edge read as a hard line. The column is
//! therefore weighed by the blend of the place that the Biomes' own warp
//! ([`crate::world_map::BIOME_BAND`]) moves it to, on top of the shared warp: the two Biomes
//! interleave in patches, islands and tongues over tens to hundreds of metres. Only the Biome
//! moves; the height, slope and temperature are the shared warp's place's. And only the top of the
//! ground follows ([`frayed_depth`]: 2 m, or a coarse level's top Voxel): the rock below is that of
//! the Biome of the column's own place, and so is the whole column where steep ground shows its
//! rock, so that a cliff face is not striped. The sea floor and the valleys
//! keep their own place (a column whose Biome is a sea or a valley row, at either place, takes
//! its own): a valley is a strip too thin to shift. The weights are
//! summed in the order of the Biomes' ids and not of the texels' corners, so which Biome a noise
//! value picks does not flip from one texel to the next (that drew a sawtooth on diagonal
//! borders). Ground, cover and trees all ask [`Column::biome`], so they agree.
//!
//! **The ground of a column** is its Biome's layers (the surface Material, a subsoil of the
//! row's depth, its strata bands, then the bedrock to [`STRATA_DEPTH`], deep rock below), and
//! five rules that come first, in this order:
//!
//! * **banks:** by a river or a lake, the top 50 cm is the Biome's bank Material;
//! * **steep ground** shows the Biome's bedrock in place of its surface and subsoil: where the
//!   map's slope is over the preset's `rock.0`, in patches of a share that rises with the slope, and
//!   everywhere from its `rock.1` ([`Look::rock`](crate::world_map::drama::Look::rock), #383:
//!   0.26 and 0.55 of the default `strong`). In canyon country and badlands the bare rock is the
//!   beds' layers instead (#418), so a wall reads as banded from outside;
//! * **above the snowline** (colder than 0 °C, the edge ragged by the noise, and [`SNOWLINE`]
//!   above the sea) the top [`SNOW_DEPTH`] is snow, whatever the Biome;
//! * **a reef** grows on the sea floor of a Biome that has a `reef_depth`, where the sea is
//!   shallower than that, in patches: the Biome's surface layer is [`REEF`];
//! * **turf** covers a shore row's ground away from the water (#533, [`biomes::Turf`]): above a
//!   height over the sea that a noise of the place moves up and down, so that the edge of the bare
//!   shore is ragged.
//!
//! The rules reach only the top (the subsoil's end at the most), so the shortcuts of `planet`
//! decide a brick to be one layer where every Biome that can weigh at it agrees and no rule can
//! reach it ([`Cover`], [`one_layer_in`]).

use brick_store::{Material, VOXELS_PER_METRE};

use crate::biomes::{self, BiomeId, SNOW_DEPTH, SNOWLINE_METRES};
use crate::detail::Cache;
use crate::rivers;
use crate::value_noise;
use crate::vines;
use crate::world_map::warp::noise_range;
use crate::world_map::{Blend, GroundSet, VOXELS_PER_POINT, keeps_own_place};

use super::filled::FillVoxel;
use super::{DEEP_ROCK, Planet, SNOW, STRATA_DEPTH};
use crate::fill;
use crate::world_map::voxels;

/// What the ground is made of, topmost first, as (depth at which the layer ends in Voxels,
/// Material), the depths written in metres. The last ends at [`STRATA_DEPTH`].
pub(super) type Strata = [(i32, Material)];

/// The Material of a reef (`materials.toml`, #294).
pub const REEF: Material = Material(crate::fill::REEF);

/// The snowline's height above the sea, in Voxels.
pub const SNOWLINE: f64 = SNOWLINE_METRES * VOXELS_PER_METRE;

/// How far the noise moves the snowline's temperature, in degrees Celsius either way: 3 °C is
/// 460 m of height.
const SNOW_EDGE: f64 = 3.0;

/// The share of the sea floor in which a reef grows, where its Biome has one.
const REEF_SHARE: f64 = 0.6;
/// How much more of the reefs' noise than [`REEF_SHARE`] counts as near a reef: the most that the
/// fill's blend of the noise under a plant can be below the noise that the plant reads, at level 0,
/// where plants are decided.
///
/// The noise's gradient, its three parts added up without their signs, is at most 4.81 a cell of
/// each octave (value noise from -1 to 1, smoothstep fades), so at most
/// `0.8 * 4.81 * (0.65 / 256 + 0.35 / 64)` = 0.031 a lattice point of the greatest move along an
/// axis. Along each axis, the plant's sample is up to 0.5 points from the floor Voxel (the plant
/// anywhere in its column) and 0.5 more by rounding to a lattice point, and the four columns'
/// samples are up to 0.5 from theirs by the same rounding: 1.5 points, 0.046. Blending the columns,
/// 2 points apart, adds their curvature's 0.0023. Together 0.049.
const REEF_RIM: f64 = 0.05;
/// How far under a reef's depth counts as near a reef: the fill blends the height between its
/// points.
const REEF_RIM_DEPTH: f64 = 8.0;

/// The share of the ground that shows its bedrock where the map's slope is `slope` (#383): 0 up
/// to the preset's `rock.0`, 1 from its `rock.1`, and between them the share of the patches that
/// is bedrock, rising in a line. Rock shows from a lower slope the stronger the preset.
pub(super) fn rock_share(slope: f64, rock: (f64, f64)) -> f64 {
    if slope <= rock.0 {
        0.0
    } else {
        ((slope - rock.0) / (rock.1 - rock.0)).min(1.0)
    }
}

/// The strata of a Biome's ground (#293): the row's surface, subsoil, bands and bedrock.
#[cfg(test)]
pub(super) fn strata(biome: BiomeId) -> &'static Strata {
    &biomes::table().get(biome).strata
}

/// Where the surface layer of a row ends, in Voxels below the ground.
fn surface_end(row: &biomes::Biome) -> f64 {
    f64::from(row.strata[0].0)
}

/// Whether the skin of vines (#530) covers the bare rock at `depth` Voxels below the ground, in
/// a Biome with `vines` on its steep rock: only near the face of steep ground (`steep`, a rise
/// over a run), above the sea (`height`), in patches. The ground's face is `depth` straight down
/// times the steepness from the Voxels seen on it. `point` is the middle of the Voxel, `size`
/// wide.
pub(super) fn skinned(
    planet: &Planet,
    vines: f64,
    depth: f64,
    height: f64,
    steep: f64,
    point: [f64; 3],
    size: f64,
) -> bool {
    vines > 0.0
        && height > VINES_ABOVE
        && steep >= VINES_STEEP
        && depth < (VINE_SKIN * steep.min(5.0)).max(size)
        && vines::covered(
            planet.map.seed(),
            point,
            planet.sea_radius(),
            size,
            vines * VINES_SHARE,
        )
}

/// The Voxels below the ground that the skin never reaches past, for Voxels `size` wide.
pub(super) fn skin_reach(size: f64) -> f64 {
    (VINE_SKIN * 5.0).max(size)
}

/// Where the subsoil of a row ends.
pub(super) fn subsoil_end(row: &biomes::Biome) -> f64 {
    f64::from(row.strata[1].0)
}

/// The Material at `depth` Voxels below the ground in `strata`: deep rock below them.
fn at_depth(strata: &Strata, depth: f64) -> Material {
    let layer = strata.iter().find(|&&(end, _)| depth < f64::from(end));
    layer.map_or(DEEP_ROCK, |&(_, material)| material)
}

/// The Material if everything from depth `shallow` to `deep` in `strata` is one.
fn one_layer(strata: &Strata, shallow: f64, deep: f64) -> Option<Material> {
    let material = at_depth(strata, shallow);
    (at_depth(strata, deep) == material
        && strata
            .iter()
            .all(|&(end, _)| !(shallow..deep).contains(&f64::from(end))))
    .then_some(material)
}

/// What can be at the ground over a brick, for the shortcuts that decide it one layer.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cover<'a> {
    /// The Biomes that can be picked over the brick.
    pub biomes: &'a [BiomeId],
    /// How deep the top rules that can apply to the brick reach, in Voxels: the banks of a river
    /// or lake near it, the snow if it can be cold and above the snowline, the reef, and the
    /// soil that steep ground and the faces of the beds' steps strip.
    pub top: f64,
    /// The layered rock bands over the brick (#418).
    pub layered: Layered,
}

impl<'a> Cover<'a> {
    /// The cover of a brick over the ground that `set` says: `banks` if a river or a lake can
    /// reach it, `highest` the highest the ground gets over it (in Voxels above the sea) and
    /// `lowest` the lowest. `bare` says whether some of its ground can be stripped to rock.
    pub fn new(
        set: &'a GroundSet,
        banks: bool,
        lowest: f64,
        highest: f64,
        bare: bool,
    ) -> Cover<'a> {
        let table = crate::biomes::table();
        let mut top: f64 = if banks { rivers::BANK_DEPTH } else { 0.0 };
        if highest >= SNOWLINE && set.coldest < SNOW_EDGE {
            top = top.max(f64::from(SNOW_DEPTH));
        }
        for &id in set.biomes() {
            let row = table.get(id);
            if bare {
                top = top.max(subsoil_end(row));
            }
            if let Some(turf) = row.turf
                && highest >= turf.from - turf.ragged
            {
                top = top.max(turf.depth);
            }
            // A reef grows on the sea floor shallower than the row's depth.
            if row.reef_depth > 0 && highest > -f64::from(row.reef_depth) && lowest < 0.0 {
                top = top.max(surface_end(row));
            }
        }
        Cover {
            biomes: set.biomes(),
            top,
            layered: Layered::NONE,
        }
    }
}

/// The Material if every Biome of `cover` has the one layer from depth `shallow` to `deep`, and
/// no rule can change it: the brick is below the reach of the top rules. Below the subsoil the
/// Biome's strata may follow the beds' layers instead of depth (#418), if `cover.layered` says
/// they can.
pub(super) fn one_layer_in(cover: Cover, shallow: f64, deep: f64) -> Option<Material> {
    if shallow <= cover.top {
        return None;
    }
    // Deep rock is below every Biome's strata, and the beds' layers are not there.
    if shallow >= f64::from(STRATA_DEPTH) {
        return (!cover.biomes.is_empty()).then_some(DEEP_ROCK);
    }
    if deep >= f64::from(STRATA_DEPTH) {
        return None;
    }
    let table = biomes::table();
    let mut found = None;
    for &id in cover.biomes {
        let row = table.get(id);
        let subsoil = subsoil_end(row);
        let layered_here = cover.layered.possible && !row.bands.is_empty();
        let material = if !layered_here || deep < subsoil {
            // All above the subsoil, or the bands cannot apply here: the row's strata by depth.
            one_layer(&row.strata, shallow, deep)?
        } else {
            // The depth range reaches into the layers below the subsoil.
            let layer = cover.layered.material?;
            if shallow < subsoil {
                // The part above the subsoil stays by depth: it must be the same Material, with
                // no boundary in it.
                if at_depth(&row.strata, shallow) != layer
                    || row.strata.iter().any(|&(end, _)| {
                        let end = f64::from(end);
                        end > shallow && end < subsoil
                    })
                {
                    return None;
                }
            }
            if !cover.layered.certain {
                // Some columns of the brick may keep the depth strata below the subsoil: those
                // must be the same Material too.
                let from = shallow.max(subsoil);
                if one_layer(&row.strata, from, deep)? != layer {
                    return None;
                }
            }
            layer
        };
        if *found.get_or_insert(material) != material {
            return None;
        }
    }
    found
}

/// How deep the ground of a column of Voxels `size` wide follows the Biomes' own warp (#362), in
/// Voxels: the top 2 m, and never less than the one Voxel that is the top of a coarse column, so
/// that every level shows the same border. Below it the rock is of the column's own place, so that
/// the ragged border is not a ragged wall as deep as the strata. A column whose steep ground shows
/// its rock does not follow at all: its face is within this depth.
pub fn frayed_depth(size: f64) -> f64 {
    f64::from(voxels(2.0)).max(size)
}

/// The octaves of the mixing noise: (cell in lattice points, weight). The two coarse octaves
/// are kept at the far ground's level 11, so the band across a border is there too (#362).
const MIX: [(i32, f64); 4] = [(8192, 0.45), (4096, 0.35), (512, 0.12), (128, 0.08)];
/// The octaves of the patches of the reef and of the steep ground.
const PATCHES: [(i32, f64); 2] = [(256, 0.65), (64, 0.35)];
/// The octaves of the noise that fades layered rock in over the band at a Province border (#418):
/// broad patches (410 m and 102 m cells) so the switch from depth bands to the beds' layers is
/// diffuse, not a line.
const FADE: [(i32, f64); 2] = [(4096, 0.60), (1024, 0.40)];
/// The octaves of the edge of the turf: 12.8 m and 3.2 m.
const TURF: [(i32, f64); 2] = [(128, 0.6), (32, 0.4)];
/// How much the noise is stretched about its middle: a sum of value noises sits near its middle.
const GAIN: f64 = 1.6;
/// The least steepness (rise over run) of ground that vines cling to.
pub(super) const VINES_STEEP: f64 = 0.6;
/// How far the skin of vines goes into the face, in Voxels (15 cm).
const VINE_SKIN: f64 = 3.0;
/// The share of a steep face under the skin at a Biome's full `vines`.
const VINES_SHARE: f64 = 0.6;
/// No vines this near the sea: 1 m.
const VINES_ABOVE: f64 = 20.0;

/// The noises that mix the Biomes, of one Planet.
#[derive(Clone, Copy, Debug)]
pub(super) struct Mixer {
    seed: u64,
    /// Radius of sea level in lattice points.
    sea: f64,
    /// The map's slope from which the ground shows its bedrock in patches, and from which it is
    /// wholly bedrock: the preset's ([`Look::rock`](crate::world_map::drama::Look::rock)).
    rock: (f64, f64),
}

impl Mixer {
    pub fn new(seed: u64, radius: i32, rock: (f64, f64)) -> Mixer {
        Mixer {
            seed: seed ^ 0x6d69_7869_6e67_0294,
            sea: f64::from(radius) / VOXELS_PER_POINT,
            rock,
        }
    }

    /// The slope from which the ground shows its bedrock in patches (the first) and from which it
    /// is wholly bedrock (the second).
    pub fn rock(&self) -> (f64, f64) {
        self.rock
    }

    /// A smooth noise of the place under `point` (`radius` from the centre), in `[0, 1]` and
    /// around 0.5, of the octaves that a Voxel `size` Voxels wide has, with the corners of the
    /// last cells in `kept`. It is the same at every depth of a column.
    fn noise(
        &self,
        salt: u64,
        octaves: &[(i32, f64)],
        point: [f64; 3],
        radius: f64,
        size: f64,
        kept: &mut [Option<crate::Corners>],
    ) -> f64 {
        let scale = self.sea / radius;
        let at = point.map(|c| crate::round_i32(c * scale));
        let mut total = 0.0;
        for (k, (&(cell, weight), kept)) in octaves.iter().zip(kept).enumerate() {
            if f64::from(cell) * VOXELS_PER_POINT >= 4.0 * size {
                let salt = self.seed ^ salt ^ (k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                total += weight * value_noise(salt, at, cell, kept);
            }
        }
        (0.5 + 0.5 * GAIN * total).clamp(0.0, 1.0)
    }

    /// The least and the greatest that [`Mixer::noise`] (with these `octaves` and `salt`) can be
    /// at any point of the box that has `corners` (the eight, of a box at most a few Voxels
    /// wide), of the octaves that a Voxel `size` wide has. The point of the noise is the point
    /// brought to sea level along its radius and rounded to a lattice point: the box of those is
    /// found with a margin, cut at the lattice planes, and the noise is between the least and the
    /// greatest of its values at the corners of the pieces (in a lattice cell the noise is
    /// multilinear in the fades of the point, so it is most and least at the corners of a box).
    fn range(
        &self,
        salt: u64,
        octaves: &[(i32, f64)],
        corners: &[[f64; 3]; 8],
        size: f64,
    ) -> (f64, f64) {
        let (least, most) = noise_range(
            self.sea,
            octaves,
            |k| self.seed ^ salt ^ (k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15),
            corners,
            size,
        );
        let map = |total: f64| (0.5 + 0.5 * GAIN * total).clamp(0.0, 1.0);
        (map(least), map(most))
    }

    /// The least and the greatest of the mixing noise over a box, see [`Mixer::range`].
    pub fn mixing_range(&self, corners: &[[f64; 3]; 8], size: f64) -> (f64, f64) {
        self.range(0x01, &MIX, corners, size)
    }

    /// The noise that fades layered rock in at a Province border (#418), in `[0, 1]`.
    pub(super) fn fade(
        &self,
        point: [f64; 3],
        radius: f64,
        size: f64,
        kept: &mut [Option<crate::Corners>],
    ) -> f64 {
        self.noise(0x03, &FADE, point, radius, size, kept)
    }

    /// The least and the greatest of [`Mixer::fade`] over a box, see [`Mixer::range`].
    pub fn fade_range(&self, corners: &[[f64; 3]; 8], size: f64) -> (f64, f64) {
        self.range(0x03, &FADE, corners, size)
    }
}

/// Whether the rock of a brick takes its colour bands from the beds' layers (#418), over every
/// point of it: if they can apply at some point, if they apply at every point, and the one
/// Material they take if all candidate Biomes agree.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Layered {
    pub possible: bool,
    pub certain: bool,
    pub material: Option<Material>,
}

impl Layered {
    pub const NONE: Layered = Layered {
        possible: false,
        certain: false,
        material: None,
    };

    /// The colour bands over a brick from what [`crate::strata::Strata::layered_over`] found and
    /// the Biomes that can be picked there: the one Material if every layered point is in one
    /// layer of one Bed and every candidate Biome with bands gives it the same Material.
    pub fn from_over(
        over: &crate::strata::LayerOver,
        strata: &crate::strata::Strata,
        biomes: &[BiomeId],
    ) -> Layered {
        if !over.possible {
            return Layered::NONE;
        }
        let table = biomes::table();
        let mut material = None;
        if let Some((site, pair, hard)) = over.one {
            let bed = strata.bed(site);
            for &id in biomes {
                let bands = &table.get(id).bands;
                if bands.is_empty() {
                    continue;
                }
                let pick = bed.band_pick(pair, bands.len());
                let (hard_material, soft_material) = bands[pick];
                let m = if hard { hard_material } else { soft_material };
                if *material.get_or_insert(m) != m {
                    material = None;
                    break;
                }
            }
        }
        Layered {
            possible: true,
            certain: over.certain,
            material,
        }
    }
}

/// The ground at one point: what the Material of a depth in its column is. See the module
/// documentation.
pub(super) struct Column<'a> {
    /// What the map weighs at the column's own place.
    pub blend: &'a Blend,
    /// The ground's height above the sea, in Voxels, and whether a river or a lake's bank is here.
    pub height: f64,
    pub bank: bool,
    /// How many times as steep as the map's slope the beds' step makes the ground here (#418): 1
    /// but on the face of a step.
    pub steepening: f64,
    point: [f64; 3],
    radius: f64,
    size: f64,
    planet: &'a Planet,
    mixer: &'a Mixer,
    cache: &'a mut Cache,
    /// The Biome of the column's ground and the one below it, and the mixing noise, found when
    /// first asked for.
    biome: Option<BiomeId>,
    own: Option<BiomeId>,
    mixing: Option<f64>,
    patches: Option<f64>,
}

impl<'a> Column<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        blend: &'a Blend,
        mixer: &'a Mixer,
        planet: &'a Planet,
        point: [f64; 3],
        radius: f64,
        size: f64,
        height: f64,
        bank: bool,
        biome: Option<BiomeId>,
        cache: &'a mut Cache,
    ) -> Column<'a> {
        Column {
            blend,
            height,
            bank,
            steepening: 1.0,
            point,
            radius,
            size,
            planet,
            mixer,
            cache,
            biome,
            own: biome,
            mixing: None,
            patches: None,
        }
    }

    fn mixing(&mut self) -> f64 {
        if let Some(m) = self.mixing {
            return m;
        }
        let m = self.mixer.noise(
            0x01,
            &MIX,
            self.point,
            self.radius,
            self.size,
            &mut self.cache.mix[..MIX.len()],
        );
        *self.mixing.insert(m)
    }

    fn patches(&mut self) -> f64 {
        if let Some(p) = self.patches {
            return p;
        }
        let p = self.mixer.noise(
            0x02,
            &PATCHES,
            self.point,
            self.radius,
            self.size,
            &mut self.cache.mix[MIX.len()..MIX.len() + PATCHES.len()],
        );
        *self.patches.insert(p)
    }

    /// Whether the column's ground is high enough over the sea for the turf of its row.
    fn turfed(&mut self, turf: biomes::Turf) -> bool {
        let over = self.height - turf.from;
        // The noise moves the edge by `ragged` at most: it is asked only between the two.
        if over.abs() >= turf.ragged {
            return over >= 0.0;
        }
        let noise = self.mixer.noise(
            0x03,
            &TURF,
            self.point,
            self.radius,
            self.size,
            &mut self.cache.mix[MIX.len() + PATCHES.len()..],
        );
        over >= (noise - 0.5) * 2.0 * turf.ragged
    }

    /// The column as the fill (#562) reads it: [`crate::fill::Column::flags`] and `turf_from`.
    pub(super) fn fill_words(&mut self) -> (u32, i32) {
        let rocky = self.rocky();
        let own = self.own_biome();
        let top = if rocky { own } else { self.biome() };
        let temperature = self.blend.temperature;
        let cold =
            temperature < SNOW_EDGE && temperature + (self.mixing() - 0.5) * 2.0 * SNOW_EDGE < 0.0;
        let turf_from = biomes::table().get(top).turf.map_or(0.0, |turf| {
            let noise = self.mixer.noise(
                0x03,
                &TURF,
                self.point,
                self.radius,
                self.size,
                &mut self.cache.mix[MIX.len() + PATCHES.len()..],
            );
            turf.from + (noise - 0.5) * 2.0 * turf.ragged
        });
        let flags = u32::from(rocky) * crate::fill::ROCKY + u32::from(cold) * crate::fill::COLD;
        // The noise of the reefs' patches, as a whole number that the fill blends.
        let patches = (self.patches() * f64::from(fill::PATCH_ONE)) as u32;
        let patches = patches.min(fill::PATCH_ONE - 1) << fill::PATCH_SHIFT;
        (
            u32::from(own.0) | u32::from(top.0) << 8 | flags << 16 | patches,
            (turf_from * 256.0).round() as i32,
        )
    }

    /// The Biome of the column's own place, which its ground has below [`frayed_depth`]: the one
    /// that the mixing noise picks of the blend there.
    pub(super) fn own_biome(&mut self) -> BiomeId {
        if let Some(id) = self.own {
            return id;
        }
        let id = self.pick(self.blend);
        *self.own.insert(id)
    }

    /// The Biome of the column, which the top of its ground and what grows there have: the one
    /// that the mixing noise picks of the blend where the Biomes' own warp moves the column
    /// (#362), or of the blend at its own place if either of the two is a sea floor or a valley
    /// ([`keeps_own_place`]).
    pub fn biome(&mut self) -> BiomeId {
        if let Some(id) = self.biome {
            return id;
        }
        let own = self.own_biome();
        let id = if keeps_own_place(own) {
            own
        } else {
            let frayed = self
                .planet
                .map
                .frayed_blend(self.point, self.size, &mut self.cache.warp);
            let moved = self.pick(&frayed);
            if keeps_own_place(moved) { own } else { moved }
        };
        *self.biome.insert(id)
    }

    /// The first Biome of `blend` whose cumulative weight is above the mixing noise.
    fn pick(&mut self, blend: &Blend) -> BiomeId {
        let [a, b, c, d] = blend.biomes;
        let positive = blend.weights.iter().filter(|&&w| w > 0.0).count();
        if a == b && b == c && c == d {
            a
        } else if positive <= 1 {
            // Only one Biome has any weight, so the mixing noise cannot pick another (its sum is
            // 1, and a noise in [0, 1] is never above it). Skip the noise.
            blend
                .biomes
                .into_iter()
                .zip(blend.weights)
                .find_map(|(id, w)| (w > 0.0).then_some(id))
                .unwrap_or(d)
        } else {
            let mixing = self.mixing();
            let mut total = 0.0;
            // The last Biome with a weight, if the noise is above the sum (it is below 1).
            let mut chosen = d;
            for (id, weight) in blend.biomes.into_iter().zip(blend.weights) {
                if weight > 0.0 {
                    chosen = id;
                    total += weight;
                    if mixing < total {
                        break;
                    }
                }
            }
            chosen
        }
    }

    /// The Material at `depth` Voxels below the ground, which is more than 0.
    pub fn material(&mut self, depth: f64) -> Material {
        self.material_with(depth, true)
    }

    /// The Material at `depth` Voxels below the top of an added Formation, which takes the
    /// Biome's strata by depth below its own top (ADR 0012) and never the beds' layers.
    pub fn material_added(&mut self, depth: f64) -> Material {
        self.material_with(depth, false)
    }

    /// Whether this column's ground is steep enough to show rock: by the map's slope, or by that of
    /// the face of a beds' step (#418), so a small cliff on gentle land is bare and the ground
    /// above and below it is not.
    fn rocky(&mut self) -> bool {
        let share = rock_share(self.blend.slope * self.steepening, self.mixer.rock());
        share > 0.0 && (share >= 1.0 || self.patches() < share)
    }

    /// The Biome whose ground is at `depth` Voxels below the top of the column.
    pub(super) fn biome_at_depth(&mut self, depth: f64) -> BiomeId {
        // Rock is never moved (#362): a steep face shows less than the top 2 m of each of its
        // columns, so a column that shows rock is its own place's all the way down.
        if !self.rocky() && depth < frayed_depth(self.size) {
            self.biome()
        } else {
            self.own_biome()
        }
    }

    /// Whether the ground at `depth` Voxels is rock that steep ground strips bare, in place of the
    /// Biome's surface and subsoil: its bedrock, or the beds' layers (#418).
    pub fn bare(&mut self, depth: f64) -> bool {
        if self.bank && depth < rivers::BANK_DEPTH {
            return false;
        }
        self.rocky() && depth < subsoil_end(biomes::table().get(self.own_biome()))
    }

    /// The Material of the ground of the fill's Voxel `voxel`, under ground `height` (in the
    /// fill's whole numbers, over the Voxel's altitude): [`fill::material`], with what plain
    /// ground never has laid over it: a water's bank and the vines on a cliff.
    pub(super) fn material_filled(
        &mut self,
        rows: &[i32],
        beds: &[i32],
        voxel: &FillVoxel,
        height: i32,
    ) -> Material {
        let level = (self.size as u32).trailing_zeros();
        let seen = fill::seen_depth(level, height - voxel.alt);
        let cut = fill::FRAYED_DEPTH.max(1 << level) * 256;
        let column = voxel.column;
        if seen < fill::STRATA_DEPTH * 256 {
            let rocky = column.flags >> 16 & fill::ROCKY != 0;
            let shift = if !rocky && seen < cut { 8 } else { 0 };
            let row = biomes::table().get(BiomeId((column.flags >> shift & 255) as u8));
            let depth = f64::from(seen) / 256.0;
            if self.bank && depth < rivers::BANK_DEPTH {
                return row.bank;
            }
            if rocky && depth < subsoil_end(row) && self.vined(row.vines, depth) {
                return vines::CLIFF_VINE;
            }
        }
        let material = fill::material(rows, beds, column, height, seen, voxel.alt, cut);
        Material(material)
    }

    /// Whether the fill may have put a reef on the floor here: the patch, or its rim, where the
    /// fill's blend of the noise can differ from the noise at the point. No sea plant stands
    /// where this holds (#562).
    pub(super) fn near_reef(&mut self) -> bool {
        let depth = f64::from(biomes::table().get(self.biome()).reef_depth);
        depth > 0.0
            && self.height < 0.0
            && self.height > -depth - REEF_RIM_DEPTH
            && self.patches() < REEF_SHARE + REEF_RIM
    }

    /// Whether a warm sea's reef covers the floor at `depth`, in the Biome of `row`.
    fn reefed(&mut self, row: &biomes::Biome, depth: f64) -> bool {
        row.reef_depth > 0
            && depth < surface_end(row)
            && self.height < 0.0
            && self.height > -f64::from(row.reef_depth)
            && self.patches() < REEF_SHARE
    }

    fn material_with(&mut self, depth: f64, ground: bool) -> Material {
        if depth >= f64::from(STRATA_DEPTH) {
            return DEEP_ROCK;
        }
        let rocky = self.rocky();
        let id = self.biome_at_depth(depth);
        let row = biomes::table().get(id);
        if self.bank && depth < rivers::BANK_DEPTH {
            return row.bank;
        }
        if rocky && depth < subsoil_end(row) {
            if ground && self.vined(row.vines, depth) {
                return vines::CLIFF_VINE;
            }
            // The wall itself shows the beds' layers (#418), or it would hide every band.
            if ground
                && !row.bands.is_empty()
                && let Some(material) = self.layered(id)
            {
                return material;
            }
            return row.bedrock;
        }
        if depth < f64::from(SNOW_DEPTH)
            && self.height >= SNOWLINE
            && self.blend.temperature < SNOW_EDGE
            && self.blend.temperature + (self.mixing() - 0.5) * 2.0 * SNOW_EDGE < 0.0
        {
            return SNOW;
        }
        if self.reefed(row, depth) {
            return REEF;
        }
        if let Some(turf) = row.turf
            && depth < turf.depth
            && self.turfed(turf)
        {
            return turf.material;
        }
        if ground
            && depth >= subsoil_end(row)
            && !row.bands.is_empty()
            && let Some(material) = self.layered(id)
        {
            return material;
        }
        at_depth(&row.strata, depth)
    }

    /// [`skinned`] for this column's Voxel at `depth`.
    fn vined(&mut self, vines: f64, depth: f64) -> bool {
        skinned(
            self.planet,
            vines,
            depth,
            self.height,
            self.blend.slope * self.steepening,
            self.point,
            self.size,
        )
    }

    /// The Material of the beds' layers at `depth` Voxels below the ground (#418), if this
    /// column's rock takes them, for the Biome `id` there: its Province's Bed has bands, the layers are thick enough for
    /// the Voxel, and the border fade is inside its share.
    fn layered(&mut self, id: BiomeId) -> Option<Material> {
        let strata = &self.planet.strata;
        if !strata.bands_visible(self.size) || self.radius <= 0.0 {
            return None;
        }
        let up = self.point.map(|c| c / self.radius);
        let place = strata.place(&self.planet.map, up, &mut self.cache.strata);
        let bed = strata.bed(place.site);
        if !bed.bands || !bed.layers_visible(self.size) {
            return None;
        }
        if place.inside < 1.0 {
            let fade = self
                .mixer
                .fade(self.point, self.radius, self.size, &mut self.cache.fade);
            if fade >= place.inside {
                return None;
            }
        }
        let w = (self.radius - self.planet.sea_radius()) - bed.plane(up);
        let (pair, hard) = bed.layer(w);
        let bands = &biomes::table().get(id).bands;
        let pick = bed.band_pick(pair, bands.len());
        let (hard_material, soft_material) = bands[pick];
        Some(if hard { hard_material } else { soft_material })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_map::Strength;

    #[test]
    fn rock_shows_from_a_slope_that_falls_with_the_preset_and_is_whole_above_it() {
        for s in Strength::ALL {
            let (from, full) = s.look().rock;
            assert_eq!(rock_share(0.0, (from, full)), 0.0);
            assert_eq!(rock_share(from, (from, full)), 0.0);
            assert_eq!(rock_share(full, (from, full)), 1.0);
            assert_eq!(rock_share(full * 3.0, (from, full)), 1.0);
            let mid = rock_share((from + full) / 2.0, (from, full));
            assert!((mid - 0.5).abs() < 1e-12, "{mid}");
            let mut last = 0.0;
            for k in 0..=100 {
                let share = rock_share(f64::from(k) * 0.01, (from, full));
                assert!(share >= last);
                last = share;
            }
        }
        // The same slope shows more rock the stronger the preset, from the old 0.28 and 0.55.
        let at = |s: Strength| rock_share(0.5, s.look().rock);
        assert!(
            at(Strength::Mild) < at(Strength::Medium)
                && at(Strength::Medium) < at(Strength::Strong)
        );
    }
}
