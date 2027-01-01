//! Where the start's self-check makes regions both ways: the Spawn, and one place for each rule
//! of the fill that the Spawn's ground may not show (#562): a cube edge, snow and the rock's
//! colour bands.

use brick_store::BrickCoord;
use planet_gen::fill::{self, Column, Place};
use planet_gen::heights::{HeightMaker, TileKey};
use planet_gen::planet::Planet;
use planet_gen::planet::plain::Region;

/// A region's side in bricks.
const SIDE: u32 = 2;
/// Directions looked at along each side of a cube face, for snow and colour bands.
const LATTICE: u32 = 32;
/// The most tiles whose columns are worked out in the search for one rule: a Planet may have
/// no such ground, and the start does not wait long to learn it.
const TRIED: usize = 192;
/// The tiles of one piece of the search.
const PIECE: usize = 16;
/// A tile's points along a side.
const TILE: usize = 64;

/// The regions of the self-check. A rule that the Planet shows nowhere has no region.
pub(super) fn regions(planet: &Planet, maker: &HeightMaker<'_>, threads: usize) -> Vec<Region> {
    let spawn = planet.spawn();
    let mut regions: Vec<Region> = [0, 3]
        .map(|level| {
            let width = 8.0 * f64::from(1u32 << level);
            Region {
                level,
                first: spawn.map(|c| (c / width).floor() as i32 - 1),
                bricks: SIDE,
            }
        })
        .to_vec();
    regions.push(on_an_edge(planet, maker));
    regions.extend(snow(planet, maker, threads));
    regions.extend(bands(planet, maker, threads));
    regions
}

/// The region of level 0 round the point at `altitude` Voxels over the sea along `up`.
fn region_at(planet: &Planet, up: [f64; 3], altitude: f64) -> Region {
    let radius = planet.sea_radius() + altitude;
    Region {
        level: 0,
        first: up.map(|c| (c * radius / 8.0).floor() as i32 - SIDE as i32 / 2),
        bricks: SIDE,
    }
}

/// The tile of level 0 under the direction `up`.
fn tile_under(planet: &Planet, up: [f64; 3]) -> TileKey {
    let first = region_at(planet, up, 0.0).first;
    Place::new(planet.sea_radius(), 0, BrickCoord(first)).tiles()[0]
}

fn unit(direction: [f64; 3]) -> [f64; 3] {
    let long = direction.iter().map(|c| c * c).sum::<f64>().sqrt();
    direction.map(|c| c / long)
}

/// The ground across the edge between the +x and +y faces.
fn on_an_edge(planet: &Planet, maker: &HeightMaker<'_>) -> Region {
    let up = unit([1.0, 1.0, 0.3]);
    let tile = tile_under(planet, up);
    // The ground under `up` itself: at the tile's corner it can be bricks higher or lower.
    let [i, j] = point_under(planet, tile, up);
    let ground = maker.tiles(&[tile], 1)[0].ground[j * TILE + i];
    region_at(planet, up, f64::from(ground) / 256.0)
}

/// The point of `tile` nearest under the direction `up`: [`up_of`] the other way round.
fn point_under(planet: &Planet, tile: TileKey, up: [f64; 3]) -> [usize; 2] {
    let major = usize::from(tile.face / 2);
    let size = f64::from(1u32 << tile.level);
    std::array::from_fn(|a| {
        // Only to choose a place, as in `up_of`.
        #[allow(clippy::disallowed_methods)]
        let angle = (up[(major + 1 + a) % 3] / up[major].abs()).atan();
        let point = (angle * planet.sea_radius() / size).round() as i64;
        (point - i64::from(tile.at[a]) * TILE as i64).clamp(0, TILE as i64 - 1) as usize
    })
}

/// The direction of column `(i, j)` of `tile`.
fn up_of(planet: &Planet, tile: TileKey, i: usize, j: usize) -> [f64; 3] {
    let size = f64::from(1u32 << tile.level);
    // Only to choose a place: the fill's own arithmetic decides what is there.
    #[allow(clippy::disallowed_methods)]
    let tangent = |a: usize, step: usize| {
        let point = i64::from(tile.at[a]) * TILE as i64 + (step * fill::STEP) as i64;
        (point as f64 * size / planet.sea_radius()).tan()
    };
    let major = usize::from(tile.face / 2);
    let mut through = [0.0; 3];
    through[major] = if tile.face.is_multiple_of(2) {
        1.0
    } else {
        -1.0
    };
    through[(major + 1) % 3] = tangent(0, i);
    through[(major + 2) % 3] = tangent(1, j);
    unit(through)
}

/// The directions of a lattice over the whole Planet, with the map's elevation there in Voxels,
/// those of land only.
fn land(planet: &Planet) -> Vec<([f64; 3], f64)> {
    let map = planet.map();
    let step = 2.0 / f64::from(LATTICE);
    let mut found = Vec::new();
    for face in 0..6 {
        for j in 0..LATTICE {
            for i in 0..LATTICE {
                let [u, v] = [i, j].map(|n| (f64::from(n) + 0.5) * step - 1.0);
                let mut through = [0.0; 3];
                through[face / 2] = if face % 2 == 0 { 1.0 } else { -1.0 };
                through[(face / 2 + 1) % 3] = u;
                through[(face / 2 + 2) % 3] = v;
                let up = unit(through);
                let elevation = map.sample(up).elevation_voxels();
                if elevation > 0.0 {
                    found.push((up, elevation));
                }
            }
        }
    }
    found
}

/// The first of the `ups`, in their order, whose tile has a column that `wanted` gives an
/// altitude for: the region of level 0 there.
fn first_column(
    planet: &Planet,
    maker: &HeightMaker<'_>,
    ups: &[([f64; 3], f64)],
    threads: usize,
    wanted: impl Fn(Column, i32) -> Option<f64> + Sync,
) -> Option<Region> {
    let tried = &ups[..ups.len().min(TRIED)];
    tried.chunks(PIECE).find_map(|piece| {
        let tiles: Vec<TileKey> = piece
            .iter()
            .map(|&(up, _)| tile_under(planet, up))
            .collect();
        let heights = maker.tiles(&tiles, threads);
        let columns = machine::par_map(&tiles, 1, threads, |&t| planet.fill_columns(t));
        tiles
            .iter()
            .zip(heights.iter().zip(&columns))
            .find_map(|(&tile, (heights, columns))| {
                // The last row and column of columns are the next tile's points.
                (0..(fill::SIDE - 1) * (fill::SIDE - 1)).find_map(|n| {
                    let (i, j) = (n % (fill::SIDE - 1), n / (fill::SIDE - 1));
                    let ground = heights.ground[j * fill::STEP * TILE + i * fill::STEP];
                    let altitude = wanted(columns[j * fill::SIDE + i], ground)?;
                    Some(region_at(planet, up_of(planet, tile, i, j), altitude))
                })
            })
    })
}

/// Ground that lies under snow: cold, and above the snowline.
fn snow(planet: &Planet, maker: &HeightMaker<'_>, threads: usize) -> Option<Region> {
    let mut ups = land(planet);
    ups.retain(|&(_, elevation)| elevation * 256.0 >= f64::from(fill::SNOWLINE));
    // The coldest first: the farthest from the equator, round the axis `y`.
    ups.sort_by(|a, b| b.0[1].abs().total_cmp(&a.0[1].abs()));
    first_column(planet, maker, &ups, threads, |column, ground| {
        (column.flags >> 16 & fill::COLD != 0 && ground >= fill::SNOWLINE)
            .then(|| f64::from(ground) / 256.0)
    })
}

/// Rock that shows a bed's colour layers: bare at the top, or else where they begin under the
/// subsoil.
fn bands(planet: &Planet, maker: &HeightMaker<'_>, threads: usize) -> Option<Region> {
    let rows = fill::rows();
    let mut ups = land(planet);
    // The highest first: rock shows there.
    ups.sort_by(|a, b| b.1.total_cmp(&a.1));
    // Every third, so that the search is not all one range of mountains.
    let spread: Vec<_> = (0..3)
        .flat_map(|from| ups.iter().skip(from).step_by(3).copied())
        .collect();
    first_column(planet, maker, &spread, threads, |column, ground| {
        let row = &rows[(column.flags & 255) as usize * fill::ROW_WORDS..][..fill::ROW_WORDS];
        if column.site < 0 || row[1] <= 0 {
            return None;
        }
        let rocky = column.flags >> 16 & fill::ROCKY != 0;
        // In 1/256 Voxel. Deeper than where the layers begin, a whole region is often one
        // layer: one Material, which shows little of the rule.
        let depth = if rocky { 0 } else { row[2] };
        Some(f64::from(ground - depth) / 256.0)
    })
}
