
#[test]
#[ignore]
fn tmp_dump_level_0() {
    use std::io::Write;
    let planet = Planet::new(WorldMap::for_tests(SEED));
    let sites = everywhere(&planet);
    let source = PlanetSource::new(planet);
    let mut out = std::fs::File::create(std::env::var("DUMP").unwrap()).unwrap();
    for at in &sites {
        let centre = at.map(|c| (c / 8.0).floor() as i32);
        for k in 0..27 {
            let offset = [k % 3 - 1, k / 3 % 3 - 1, k / 9 - 1];
            let coord = BrickCoord(std::array::from_fn(|a| centre[a] + offset[a]));
            let brick = source.brick(0, coord);
            let (mut hash, mut full) = (0xcbf2_9ce4_8422_2325, 0);
            for v in 0..512_u32 {
                let at = [(v % 8) as u8, (v / 8 % 8) as u8, (v / 64) as u8];
                full += u32::from(brick.get(at).is_some());
                hash = mix(hash, brick.get(at).map_or(u64::MAX, |m| u64::from(m.0)));
            }
            writeln!(
                out,
                "{coord:?} voxels {hash:x} filled {full} solid {} air {} clear {} water {}",
                source.solid_below(0, coord),
                source.air_below(0, coord),
                source.clear_water(0, coord),
                source.water_in_reach(0, coord),
            )
            .unwrap();
        }
    }
}
