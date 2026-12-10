//! The water side table (#366, ADR 0014) in the scene and on both backends: a brick with river or
//! lake water or a fall has an entry, a hit in it carries the entry, and the CPU's walk, the compute
//! DDA and the hardware ray queries all find the same one. Needs a Vulkan device (lavapipe in CI).

mod common;

use brick_store::{
    BRICK_SIZE, Brick, BrickCoord, BrickSource, BrickStore, Material, VoxelCoord, WaterEntry,
};
use common::{assert_agree, ray};
use planet_gen::planet::{Planet, PlanetSource};
use planet_gen::world_map::{NO_LAKE, NO_RECEIVER, WorldMap};
use render::lod::Bands;
use render::reference::{Ray, trace};
use render::scene::{Bound, Scene};
use render::{Offscreen, Resolution, RtBackend};

const STONE: Material = Material(7);
const WATER: Material = Material(27);
const SEED: u64 = 0xB4A7_A9AC;

fn entry(flow: [i8; 2], calm: u8, flags: u8) -> WaterEntry {
    WaterEntry::new([0.0, 1.0, 0.0], flow, calm, flags)
}

/// Rays straight down at the Voxel `v` from three Voxels above it.
fn down_at(v: [i32; 3]) -> Ray {
    Ray {
        cell: [v[0], v[1] + 3, v[2]],
        origin: [0.5; 3],
        dir: [0.0, -1.0, 0.0],
    }
}

/// A stone brick with a pool of water on top (mixed, with an entry), a brick of nothing but water
/// (one Material, which takes a record for its entry), a stone brick with no entry, and a water
/// brick with no entry.
fn hand_made() -> (BrickStore, [WaterEntry; 2]) {
    let (pool, flood) = (
        entry([20, -9], 40, WaterEntry::RIVER),
        entry([0, 0], 255, WaterEntry::FALL | WaterEntry::RIVER),
    );
    let mut store = BrickStore::new();
    let mut mixed = Brick::AIR;
    for x in 0..8 {
        for z in 0..8 {
            mixed.set([x, 0, z], Some(STONE));
            mixed.set([x, 1, z], Some(WATER));
        }
    }
    store.insert(BrickCoord([0, 0, 0]), mixed.clone());
    store.hold_water(0, BrickCoord([0, 0, 0]), pool);
    store.insert(BrickCoord([4, 0, 0]), Brick::solid(WATER));
    store.hold_water(0, BrickCoord([4, 0, 0]), flood);
    store.insert(BrickCoord([8, 0, 0]), mixed);
    store.insert(BrickCoord([12, 0, 0]), Brick::solid(WATER));
    (store, [pool, flood])
}

fn hand_made_rays() -> Vec<Ray> {
    // The top Voxels of the four bricks, then a few misses.
    let mut rays = vec![
        down_at([3, 1, 3]),
        down_at([4 * 8 + 3, 7, 3]),
        down_at([8 * 8 + 3, 1, 3]),
        down_at([12 * 8 + 3, 7, 3]),
    ];
    rays.push(down_at([40, 1, 40]));
    rays
}

#[test]
fn a_hit_carries_the_entry_of_its_brick_on_the_cpu_and_the_compute_path() {
    let (store, [pool, flood]) = hand_made();
    let scene = Scene::new(&store, None);
    let rays = hand_made_rays();
    // `assert_agree` compares the water of every hit, as well as the Voxel and the Material.
    assert_eq!(assert_agree("hand-made water", &rays, &scene), 4);
    let waters: Vec<_> = rays
        .iter()
        .map(|r| trace(&scene, r).map(|h| h.water))
        .collect();
    assert_eq!(
        waters,
        [
            Some(Some(pool)),
            Some(Some(flood)),
            Some(None),
            Some(None),
            None
        ]
    );
}

#[test]
fn the_hardware_path_finds_the_same_entries_as_the_compute_path() {
    let (store, _) = hand_made();
    let scene = Scene::new(&store, None);
    let mut hw =
        Offscreen::with_backend(Resolution::native(8, 8), &scene, RtBackend::Hardware).unwrap();
    if hw.rt().active != RtBackend::Hardware {
        eprintln!("skipped: {:?}", hw.rt().fallback);
        return;
    }
    let mut compute = Offscreen::new(8, 8, &scene).unwrap();
    let rays = hand_made_rays();
    let (a, b) = (hw.trace_rays(&rays), compute.trace_rays(&rays));
    for (h, c) in a.iter().zip(&b) {
        assert_eq!(h.map(|h| (h.voxel, h.water)), c.map(|c| (c.voxel, c.water)));
    }
    assert!(a.iter().flatten().filter(|h| h.water.is_some()).count() >= 2);
}

/// A water face with no entry reads as the sea within a metre of sea level and as still water
/// elsewhere, and one with an entry reads as its own: the shader's `water_read` is
/// `WaterEntry::read` (#366; nothing draws with it until ticket 2).
#[test]
fn a_water_face_with_no_entry_reads_as_the_sea_near_sea_level_and_still_water_elsewhere() {
    let (store, [pool, flood]) = hand_made();
    let scene = Scene::new(&store, None);
    let mut gpu = Offscreen::new(8, 8, &scene).unwrap();
    // The two bricks that have entries, and the brick of water that has none, at heights over
    // the sea that are on both sides of the band's edge.
    let heights = [-30.0f32, -1.0, -0.5, 0.0, 0.99, 1.0, 1.01, 2.0, 400.0];
    let at = |v: [i32; 3]| heights.map(|h| (down_at(v), h));
    let rays: Vec<(Ray, f32)> = [[3, 1, 3], [4 * 8 + 3, 7, 3], [12 * 8 + 3, 7, 3]]
        .into_iter()
        .flat_map(at)
        .collect();
    let (just_rays, over): (Vec<Ray>, Vec<f32>) = rays.iter().copied().unzip();
    let reads = gpu.trace_rays_reading_water(&just_rays, &over);
    let (mut own, mut sea, mut still) = (0, 0, 0);
    for ((ray, over), read) in rays.iter().zip(&reads) {
        let (hit, read) = read.expect("a hit");
        assert_eq!(hit.water, trace(&scene, ray).unwrap().water);
        assert_eq!(
            read,
            WaterEntry::read(hit.water, f64::from(*over)),
            "{over} m"
        );
        match hit.water {
            Some(entry) => {
                assert_eq!(read, entry);
                own += 1;
            }
            None if read == WaterEntry::SEA => sea += 1,
            None => {
                assert_eq!(read, WaterEntry::STILL);
                still += 1;
            }
        }
    }
    assert_eq!((own, sea, still), (18, 5, 4));
    assert!(own > 0 && [pool, flood].iter().all(|e| *e != WaterEntry::SEA));
}

// ---------------------------------------------------------------------------------------------
// The test Planet's own rivers and lakes, at every level of the pyramid.

fn planet() -> &'static PlanetSource {
    static SOURCE: std::sync::OnceLock<PlanetSource> = std::sync::OnceLock::new();
    SOURCE.get_or_init(|| PlanetSource::new(Planet::new(WorldMap::for_tests(SEED))))
}

fn the_planet() -> &'static Planet {
    static PLANET: std::sync::OnceLock<Planet> = std::sync::OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::for_tests(SEED)))
}

fn mix(a: u64, b: i32, c: i32) -> u64 {
    let mut h = a ^ 0x9E37_79B9_7F4A_7C15;
    for v in [b as u64, c as u64] {
        h = (h ^ v).wrapping_mul(0x0000_0100_0000_01b3);
        h ^= h >> 29;
    }
    h
}

/// Bricks of `level` over river and lake texels of the test Planet's map, at the ground, above it
/// and under it, chosen the same way every run.
fn bricks_near_water(level: usize, count: usize) -> Vec<BrickCoord> {
    let planet = the_planet();
    let map = planet.map();
    let mut texels = Vec::new();
    for f in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let t = map.texel(f, i, j);
                if t.lake != NO_LAKE || (t.drainage >= 112 && t.receiver != NO_RECEIVER) {
                    texels.push((f, i, j));
                }
            }
        }
    }
    let size = f64::from(BRICK_SIZE << level);
    (0..count as i32)
        .map(|k| {
            let h = |n: i32| mix(SEED, k * 8 + n, level as i32);
            let (f, i, j) = texels[h(0) as usize % texels.len()];
            let spread = std::f64::consts::FRAC_PI_2 / f64::from(map.size()) * 0.5;
            let middle = map.texel_direction(f, i, j);
            let shifted: [f64; 3] = std::array::from_fn(|a| {
                middle[a] + ((h(1 + a as i32) % 2001) as f64 / 1000.0 - 1.0) * spread
            });
            let length = shifted.iter().map(|c| c * c).sum::<f64>().sqrt();
            let d = shifted.map(|c| c / length);
            let height = planet.ground_height(d) + ((h(5) % 4) as f64 - 1.0) * size;
            let radius = planet.sea_radius() + height;
            let voxel = d.map(|c| (c * radius).round() as i32);
            (0..level).fold(VoxelCoord(voxel).brick(), |c, _| c.parent())
        })
        .collect()
}

/// The first Voxel of `brick` (of mip `level`) that is water, as a point in level 0 Voxels: its
/// middle.
fn a_water_voxel(level: usize, coord: BrickCoord, brick: &Brick) -> Option<[f64; 3]> {
    let origin = coord.origin().0;
    let size = f64::from(1u32 << level);
    for z in 0..8u8 {
        for y in 0..8u8 {
            for x in 0..8u8 {
                if brick.get([x, y, z]) == Some(WATER) {
                    return Some(std::array::from_fn(|a| {
                        let local = [x, y, z][a] as i32;
                        f64::from((origin[a] + local) << level) + size / 2.0
                    }));
                }
            }
        }
    }
    None
}

/// For each of the levels 0 to 8: the bricks near water that have an entry, each alone in a rings
/// scene made with the camera in the middle of that level's band, over the brick. The scene finds
/// the brick's entry; the CPU's walk, the compute path and (where there is one) the hardware path
/// find it in the hit on the brick's water.
#[test]
fn every_water_brick_near_a_river_or_lake_finds_its_entry_at_levels_0_to_8_on_both_backends() {
    let source = planet();
    let bands = Bands::with_d0(256.0);
    let bound = Bound {
        centre: [0; 3],
        radius: the_planet().max_radius(),
    };
    let (mut checked, mut gpu_checked) = (0, 0);
    for level in 0..=8usize {
        let mut found = 0;
        for coord in bricks_near_water(level, 160) {
            let brick = source.brick(level, coord);
            let Some(want) = source.water(level, coord, &brick) else {
                continue;
            };
            let Some(point) = a_water_voxel(level, coord, &brick) else {
                continue;
            };
            let mut store = BrickStore::new();
            store.build_lod(8);
            // The rings come down from the top: the bricks above it are held (as copies of it, for
            // the walk only needs them not to be air) so that they split to reach it.
            let mut above = coord;
            for l in level + 1..=8 {
                above = above.parent();
                store.hold(l, above, brick.clone(), false);
            }
            store.hold(level, coord, brick.clone(), false);
            store.hold_water(level, coord, want);
            // From the middle of the band of `level`, straight out from the water.
            let from = if level == 0 {
                bands.floor(1) * 0.5
            } else {
                (bands.floor(level) + bands.floor(level + 1)) * 0.5
            };
            let length = point.iter().map(|c| c * c).sum::<f64>().sqrt();
            let camera: [f64; 3] = std::array::from_fn(|a| point[a] + point[a] / length * from);
            let scene = Scene::rings(&store, camera, bands, bound).unwrap();
            assert_eq!(
                scene.water_entry_of(level, coord),
                Some(want),
                "level {level} {coord:?}"
            );
            let ray = ray(camera, point);
            let cpu = trace(&scene, &ray).expect("the ray reaches the brick's water");
            assert_eq!(cpu.water, Some(want), "level {level} {coord:?}: cpu");
            // The GPU, on the first few bricks of each level (a device a scene costs).
            if found < 2 {
                let gpu = Offscreen::new(8, 8, &scene).unwrap().trace_rays(&[ray]);
                let gpu = gpu[0].expect("the GPU's ray hits");
                assert_eq!(gpu.water, Some(want), "level {level} {coord:?}: compute");
                let mut hw =
                    Offscreen::with_backend(Resolution::native(8, 8), &scene, RtBackend::Hardware)
                        .unwrap();
                if hw.rt().active == RtBackend::Hardware {
                    let hit = hw.trace_rays(&[ray])[0].expect("the hardware ray hits");
                    assert_eq!(hit.water, Some(want), "level {level} {coord:?}: hardware");
                }
                gpu_checked += 1;
            }
            found += 1;
            checked += 1;
            if found == 4 {
                break;
            }
        }
        assert!(found >= 2, "level {level}: only {found} bricks with water");
    }
    eprintln!("{checked} bricks found their entry, {gpu_checked} on the GPU");
}

/// A ring patch (`recentre`) that takes a brick out and one that puts it back keep its entry: the
/// word moves with the brick's record, and a region that is packed again has it too.
#[test]
fn an_entry_survives_the_camera_leaving_and_coming_back_through_ring_patches() {
    let source = planet();
    let bands = Bands::with_d0(256.0);
    let bound = Bound {
        centre: [0; 3],
        radius: the_planet().max_radius(),
    };
    let (coord, brick, want, point) = bricks_near_water(0, 160)
        .into_iter()
        .find_map(|coord| {
            let brick = source.brick(0, coord);
            let want = source.water(0, coord, &brick)?;
            let point = a_water_voxel(0, coord, &brick)?;
            Some((coord, brick, want, point))
        })
        .expect("a level 0 brick with water");
    let mut store = BrickStore::new();
    store.build_lod(8);
    let mut above = coord;
    for l in 1..=8 {
        above = above.parent();
        store.hold(l, above, brick.clone(), false);
    }
    store.hold(0, coord, brick, false);
    store.hold_water(0, coord, want);
    let length = point.iter().map(|c| c * c).sum::<f64>().sqrt();
    let out = |distance: f64| -> [f64; 3] {
        std::array::from_fn(|a| point[a] * (1.0 + distance / length))
    };
    let mut scene = Scene::rings(&store, out(200.0), bands, bound).unwrap();
    assert_eq!(scene.water_entry_of(0, coord), Some(want), "made");
    // Away in steps of 150 Voxels until the brick has left level 0 (from 512), then back.
    let mut left = false;
    for step in (2..=10).chain((0..=9).rev()) {
        scene
            .recentre(&store, out(150.0 * f64::from(step)))
            .unwrap();
        let here = scene.water_entry_of(0, coord);
        left |= here.is_none();
        if step <= 3 {
            assert_eq!(here, Some(want), "at {step} steps out");
        }
    }
    assert!(left, "the brick left level 0");
    assert_eq!(scene.water_entry_of(0, coord), Some(want), "back");
    // And a scene made fresh where it ended up reads the same.
    let fresh = Scene::rings(&store, out(0.0), bands, bound).unwrap();
    assert_eq!(fresh.water_entry_of(0, coord), Some(want));
}

/// The side table's memory on the full-size Planet (#366): the spawn ring (20 m) and the Guard at a
/// river's and a lake's shore, packed as the client packs its first scene: how many bricks have an
/// entry, the words that they add to the scene, and what an entry is. Run by hand (it makes the
/// 320 km map and a ring of a million bricks):
/// `cargo test --release -p render --test water_entry -- --ignored --nocapture memory`
#[test]
#[ignore = "measures, on the full-size Planet; run by hand"]
fn memory_of_the_side_table_at_a_river_and_a_lake_on_the_full_size_planet() {
    use planet_gen::world_map::{WORLD_RADIUS, cache};
    use render::scene::{SOLID_FLAG, header_has_water, header_palette_len};
    let loaded = cache::load_or_build(
        cache::default_dir().as_deref(),
        SEED,
        2048,
        WORLD_RADIUS,
        machine::threads(),
    );
    let planet = Planet::new(loaded.map);
    let map = planet.map();
    let site = |wanted: &dyn Fn(&planet_gen::world_map::Texel) -> bool| {
        let mut found = Vec::new();
        for f in 0..6 {
            for j in 0..map.size() {
                for i in 0..map.size() {
                    if wanted(&map.texel(f, i, j)) {
                        found.push((f, i, j));
                    }
                }
            }
        }
        let (f, i, j) = found[found.len() / 2];
        let d = map.texel_direction(f, i, j);
        let length = d.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up = d.map(|c| c / length);
        let radius = planet.sea_radius() + planet.ground_height(up);
        up.map(|u| u * radius)
    };
    let river = site(&|t| t.elevation >= 0 && t.drainage >= 160 && t.lake == NO_LAKE);
    let lake = site(&|t| t.lake != NO_LAKE);
    for (name, at) in [("river", river), ("lake", lake)] {
        let ring = 400;
        let mut store = planet.crust_around(at, ring, render::lod::LEVELS - 1);
        let guard = planet.guard(render::lod::GUARD_FIRST..=render::lod::LEVELS - 1);
        for (level, coord, brick, solid) in guard {
            let entry = planet.water_entry(level, coord, &brick);
            store.hold(level, coord, brick, solid);
            if let Some(entry) = entry {
                store.hold_water(level, coord, entry);
            }
        }
        store.stream_from(render::lod::GUARD_FIRST);
        let bound = Bound {
            centre: [0; 3],
            radius: planet.max_radius(),
        };
        let eye: [f64; 3] = {
            let l = at.iter().map(|c| c * c).sum::<f64>().sqrt();
            std::array::from_fn(|a| at[a] * (1.0 + 40.0 / l))
        };
        let scene = Scene::rings(&store, eye, Bands::standard(1.0), bound).unwrap();
        let (mut with_entry, mut promoted) = (0usize, 0usize);
        for &entry in &scene.brick_refs {
            if entry & SOLID_FLAG != 0 {
                continue;
            }
            let header = scene.bricks[entry as usize + 16];
            if header_has_water(header) {
                with_entry += 1;
                if header_palette_len(header) == 1 {
                    promoted += 1;
                }
            }
        }
        // The ring's own entries (the scene lists the Guard only until the loader splits it): the
        // bricks of water alone among them cost a 35 word record if they are drawn, the rest a word.
        let (mut alone, mut mixed) = (0usize, 0usize);
        for coord in planet.crust_coords(at, ring) {
            if store.water_at(0, coord).is_some() {
                match store.brick(coord).map(|b| b.view()) {
                    Some(brick_store::BrickView::Solid(_)) => alone += 1,
                    _ => mixed += 1,
                }
            }
        }
        eprintln!(
            "{name}: the 20 m ring has {alone} entries on bricks of water alone and {mixed} on mixed \
             ones; drawn in full that is {:.2} MiB in the scene (35 words for the first, 1 for the rest)",
            (alone * 35 + mixed) as f64 * 4.0 / (1024.0 * 1024.0)
        );
        let refs = scene.brick_refs.len();
        // A promoted brick is a record of 35 words where a one-Material brick was a handle, and
        // any other brick with an entry has one word more.
        let added_words = promoted * 35 + (with_entry - promoted);
        eprintln!(
            "{name}: store entries {} ({} B each in its table), scene bricks listed {refs} of {} words; \
             {with_entry} have an entry, {promoted} of them promoted from one Material; the entries add \
             {added_words} words = {:.3} MiB of the scene",
            store.water_len(),
            size_of::<(BrickCoord, WaterEntry)>(),
            scene.bricks.len(),
            added_words as f64 * 4.0 / (1024.0 * 1024.0),
        );
    }
}
