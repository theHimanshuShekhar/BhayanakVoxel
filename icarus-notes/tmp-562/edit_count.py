import re
p='bins/client/examples/gpu_coarse_count.rs'
s=open(p).read()
def sub(a,b):
    global s
    assert s.count(a)==1, a
    s=s.replace(a,b)
sub('''//! that of `far_cost` on `proto/far-view-costs` (#787), at the 4090's setting 0.8. Each family is
//! timed twice: once made by the processor, and once with the fill's ground handed over for free.
//! For a region with vines' skin, laying the skin is not free: it stays on the processor.''','''//! that of `far_cost` on `proto/far-view-costs` (#787), at the 4090's setting 0.8. For each family
//! sampled, the whole region of its loader job (64 families) is made twice: once by the
//! processor, and once with the fill's ground handed over for free. A family counts a 64th part.
//! For a region with vines' skin, laying the skin is not free: it stays on the processor.''')
sub('''    /// The terrain of the family's bricks and of the ones round them.''','''    /// The terrain of the region's bricks and of the ones round them.''')
sub('''        at.iter()
            .all(|a| (0..4).contains(a))
            .then(|| (at[0] + 4 * (at[1] + 4 * at[2])) as usize)''','''        at.iter()
            .all(|a| (0..10).contains(a))
            .then(|| (at[0] + 10 * (at[1] + 10 * at[2])) as usize)''')
a=s.index('fn family(planets: &Planets');b=s.index('/// Column `index` of the sample')
s=s[:a]+'''/// What one region's families took, a family: by the processor and with the ground handed over.
#[derive(Clone)]
struct Made {
    plain: Result<(), NotPlain>,
    skin: bool,
    cpu: f64,
    left: f64,
    ground: f64,
}

fn region(planets: &Planets, level: usize, region: Region, parity: bool) -> Made {
    let below = level - 1;
    let mut plain = planets.giver.plain(region);
    // The maker's own rule: it takes a region that only vines refuse, and lays the skin.
    let skin = matches!(plain, Err(NotPlain::Vines));
    if skin {
        plain = Ok(());
    }
    assert!(planets.giver.fills(below), "level {below}");
    let parents: Vec<BrickCoord> = (0..64)
        .map(|i| [i % 4, i / 4 % 4, i / 16])
        .map(|at| BrickCoord(std::array::from_fn(|a| region.first[a] / 2 + at[a])))
        .filter(|&parent| !planets.cpu_source.air_below(level, parent))
        .collect();
    let made = |source: &dyn BrickSource| {
        let began = Instant::now();
        let mut ground = 0;
        for &parent in &parents {
            ground += usize::from(make(source, level, parent));
        }
        (began.elapsed().as_secs_f64(), ground)
    };
    let time_cpu = || made(&Memoized::with_slots(planets.cpu_source.clone(), 1 << 14));
    let time_left = || {
        let low = region.first.map(|c| c - 1);
        let terrain: Vec<Brick> = (0..1000)
            .map(|i| {
                let at = [i % 10, i / 10 % 10, i / 100];
                let c = BrickCoord(std::array::from_fn(|a| low[a] + at[a]));
                planets
                    .giver
                    .fill_at_place(&Place::new(planets.giver.sea_radius(), below as u8, c))
                    .brick()
            })
            .collect();
        let given = Given {
            planet: &planets.left,
            source: &planets.left_source,
            first: region.first,
            low,
            terrain: &terrain,
            skin,
        };
        made(&Memoized::with_slots(given, 1 << 14)).0
    };
    // Which goes first takes turns, as the Plants' places are kept for the whole process.
    let (cpu, ground, left) = if parity {
        let left = time_left();
        let (cpu, ground) = time_cpu();
        (cpu, ground, left)
    } else {
        let (cpu, ground) = time_cpu();
        (cpu, ground, time_left())
    };
    let n = parents.len().max(1) as f64;
    Made {
        plain,
        skin,
        cpu: cpu / n,
        left: left / n,
        ground: ground as f64 / n,
    }
}

fn family(
    planets: &Planets,
    level: usize,
    coord: BrickCoord,
    parity: bool,
    regions: &mut BTreeMap<[i32; 3], Made>,
    out: &mut Tally,
) {
    if planets.cpu_source.air_below(level, coord) {
        return;
    }
    let holds = Region::holding((level - 1) as u8, coord.children()[0]);
    let Made {
        plain,
        skin,
        cpu,
        left,
        ground,
    } = regions
        .entry(holds.first)
        .or_insert_with(|| region(planets, level, holds, parity))
        .clone();
    if skin {
        out.skinned.0 += 1.0;
        out.skinned.1 += cpu;
    }
    out.samples += 1;
    out.families += 1.0;
    out.seconds += cpu;
    out.any_left_seconds += left;
    out.ground += ground;
    match plain {
        Ok(()) => {
            out.plain_samples += 1;
            out.plain_families += 1.0;
            out.plain_seconds += cpu;
            out.left_seconds += left;
            out.plain_ground += ground;
        }
        Err(why) => {
            let held = out.refused.entry(format!("{why:?}")).or_default();
            held.0 += 1.0;
            held.1 += cpu;
        }
    }
}

'''+s[b:]
sub('''    let mut made = 0u64;''','''    let mut made = 0u64;
    let mut regions = BTreeMap::new();''')
s,n=re.subn(r"family\(\s*planets,\s*level,\s*brick,\s*\(made \+ index\)\.is_multiple_of\(2\),\s*&mut out,?\s*\);", "let parity = (made + index).is_multiple_of(2);\n                family(planets, level, brick, parity, &mut regions, &mut out);", s)
assert n==1
open(p,'w').write(s)
