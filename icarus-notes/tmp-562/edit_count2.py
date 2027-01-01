p='bins/client/examples/gpu_coarse_count.rs'
s=open(p).read()
head=s[:s.index('/// Weighted sums of one level')]
def sub(a,b):
    global head
    assert head.count(a)==1, a
    head=head.replace(a,b)
sub('''//! that of `far_cost` on `proto/far-view-costs` (#787), at the 4090's setting 0.8. For each family
//! sampled, the whole region of its loader job (64 families) is made twice: once by the
//! processor, and once with the fill's ground handed over for free. A family counts a 64th part.
//! For a region with vines' skin, laying the skin is not free: it stays on the processor.
//!
//! `cargo run --release -p client --example gpu_coarse_count -- [--plants normal|low]
//! [--seconds-a-place 60] [--threads N] [--place open|forest|grove|coast]`''','''//! that of `far_cost` on `proto/far-view-costs` (#787), at the 4090's setting 0.8, in two steps.
//!
//! 1. Many cheap samples of the families the view needs, each with its weight and the kind of the
//!    region of its loader job (64 families): taken, taken with vines' skin, or why refused.
//! 2. For each level and kind, a fixed list of regions, picked by weight, is made twice: by the
//!    processor, and with the fill's ground handed over for free. Caches that the whole process
//!    shares are warmed first, so that neither path pays for the other.
//!
//! For a region with vines' skin, laying the skin is not free: it stays on the processor.
//!
//! `cargo run --release -p client --example gpu_coarse_count -- [--plants normal|low]
//! [--threads N] [--picks 12] [--columns 400] [--place spawn|grove|forest|meadow|jungle|coast]`''')

col=s[s.index('/// Column `index` of the sample'):s.index('fn main()')]
main=s[s.index('fn main()'):s.index('fn percent(')]

# The new middle part.
mid='''struct Planets {
    /// Makes ground as the processor does.
    cpu: Planet,
    /// Makes what is left with the terrain handed over.
    left: Planet,
    /// Makes the terrain that is handed over.
    giver: Planet,
    cpu_source: PlanetSource,
    left_source: PlanetSource,
}

/// Makes the family as the loader does, with the Plant pass.
fn make(source: &dyn BrickSource, level: usize, parent: BrickCoord) {
    let family = Family::make(source, level, parent, 0);
    for &child in &family.plants {
        let brick = source.plant_brick(level - 1, child);
        if !brick.is_air() {
            std::hint::black_box(source.solid_below(level - 1, child));
        }
    }
    std::hint::black_box(family);
}

/// The kind of a region: what the maker does with it.
fn kind(planet: &Planet, region: Region) -> String {
    match planet.plain(region) {
        Ok(()) => "taken".to_string(),
        // The maker's own rule: it takes a region that only vines refuse, and lays the skin.
        Err(NotPlain::Vines) => "taken, vines' skin".to_string(),
        Err(why) => format!("{why:?}"),
    }
}

/// One family of the sample.
struct Sample {
    weight: f64,
    region: [i32; 3],
    kind: String,
}

/// The seconds a family of one region, by the processor and with the ground handed over.
fn time(planets: &Planets, level: usize, region: Region, parity: bool) -> Option<(f64, f64)> {
    let below = level - 1;
    let skin = matches!(planets.giver.plain(region), Err(NotPlain::Vines));
    assert!(planets.giver.fills(below), "level {below}");
    let parents: Vec<BrickCoord> = (0..64)
        .map(|i| [i % 4, i / 4 % 4, i / 16])
        .map(|at| BrickCoord(std::array::from_fn(|a| region.first[a] / 2 + at[a])))
        .filter(|&parent| !planets.cpu_source.air_below(level, parent))
        .collect();
    if parents.is_empty() {
        return None;
    }
    let made = |source: &dyn BrickSource| {
        let began = Instant::now();
        for &parent in &parents {
            make(source, level, parent);
        }
        began.elapsed().as_secs_f64() / parents.len() as f64
    };
    let low = region.first.map(|c| c - 1);
    let time_cpu = || made(&Memoized::with_slots(planets.cpu_source.clone(), 1 << 14));
    let time_left = || {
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
        made(&Memoized::with_slots(given, 1 << 14))
    };
    // Which goes first takes turns.
    Some(if parity {
        let left = time_left();
        (time_cpu(), left)
    } else {
        (time_cpu(), time_left())
    })
}

'''

# Column: collect samples.
def cs(a,b):
    global col
    assert col.count(a)==1, a
    col=col.replace(a,b)
cs('''/// Column `index` of the sample of `level` round `camera`, weighted so that the mean of the
/// columns is the whole disc.
fn column(planets: &Planets, camera: [f64; 3], level: usize, index: u64) -> Tally {
    let mut out = Tally::default();''','''/// The families of column `index` of the sample of `level` round `camera`, weighted so that the
/// mean of the columns is the whole disc.
fn column(planets: &Planets, camera: [f64; 3], level: usize, index: u64) -> Vec<Sample> {
    let mut out = Vec::new();''')
cs('''    let mut made = 0u64;
    let mut regions = BTreeMap::new();
''','''    let mut families = Vec::new();
''')
a=col.index('            if widest.split(level, distance, None)')
b=col.index('    // A point picks a column')
col=col[:a]+'''            if widest.split(level, distance, None)
                && seen.in_cap(level, brick, false)
                && !source.air_below(level, brick)
            {
                families.push(brick);
            }
        }
    }

'''+col[b:]
a=col.index('    let mut weighted = Tally::default();')
b=col.index('\n}\n',a)
col=col[:a]+'''    for brick in families {
        let region = Region::holding((level - 1) as u8, brick.children()[0]);
        out.push(Sample {
            weight,
            region: region.first,
            kind: kind(&planets.giver, region),
        });
    }
    out'''+col[b:]

def ms(a,b):
    global main
    assert main.count(a)==1, a
    main=main.replace(a,b)
ms('''    let mut seconds = 60.0;''','''    let mut picks = 12usize;
    let mut columns = 400u64;''')
ms('''            "--seconds-a-place" => seconds = value.parse().expect("seconds"),''','''            "--picks" => picks = value.parse().expect("a number"),
            "--columns" => columns = value.parse().expect("a number"),''')
ms('''        let (cpu, left, giver) = (fresh(), fresh(), fresh());
        let planets = Planets {
            cpu_source: PlanetSource::new(cpu.clone()),
            left_source: PlanetSource::new(left.clone()),
            cpu,
            left,
            giver,
        };''','''        let trio = || {
            let (cpu, left, giver) = (fresh(), fresh(), fresh());
            Planets {
                cpu_source: PlanetSource::new(cpu.clone()),
                left_source: PlanetSource::new(left.clone()),
                cpu,
                left,
                giver,
            }
        };
        // One set to warm the caches that the process shares, one to time.
        let (warm, planets) = (trio(), trio());''')
a=main.index('        let began = Instant::now();')
b=main.index('        report(camera.name, rounds, &levels);')
main=main[:a]+'''        let items: Vec<(usize, u64)> = (1..=TOP)
            .flat_map(|l| (0..columns).map(move |i| (l, i)))
            .collect();
        let made = machine::par_map(&items, 1, threads, |&(level, index)| {
            column(&planets, camera.at, level, index)
        });
        let mut levels: Vec<Vec<Sample>> = (0..TOP).map(|_| Vec::new()).collect();
        for (&(level, _), one) in items.iter().zip(made) {
            levels[level - 1].extend(one);
        }

        // The regions to time: for each level and kind, `picks` by weight.
        let mut chosen: Vec<(usize, String, [i32; 3])> = Vec::new();
        for (level, samples) in levels.iter().enumerate() {
            let mut kinds: BTreeMap<&str, Vec<&Sample>> = BTreeMap::new();
            for sample in samples {
                kinds.entry(&sample.kind).or_default().push(sample);
            }
            for (kind, of) in kinds {
                let whole: f64 = of.iter().map(|s| s.weight).sum();
                let (mut at, mut i) = (0.0, 0);
                for sample in of {
                    at += sample.weight;
                    while i < picks && at >= whole * (i as f64 + 0.5) / picks as f64 {
                        chosen.push((level + 1, kind.to_string(), sample.region));
                        i += 1;
                    }
                }
            }
        }
        // A region picked more than once is timed once.
        let mut distinct: Vec<(usize, [i32; 3])> =
            chosen.iter().map(|(l, _, r)| (*l, *r)).collect();
        distinct.sort_unstable();
        distinct.dedup();
        let region = |level: usize, first: [i32; 3]| {
            Region::holding((level - 1) as u8, BrickCoord(first))
        };
        machine::par_map(&distinct, 1, threads, |&(level, first)| {
            time(&warm, level, region(level, first), true);
        });
        let order: Vec<(usize, (usize, [i32; 3]))> =
            distinct.iter().copied().enumerate().collect();
        let timed = machine::par_map(&order, 1, threads, |&(i, (level, first))| {
            time(&planets, level, region(level, first), i.is_multiple_of(2))
        });
        let timed: BTreeMap<(usize, [i32; 3]), (f64, f64)> = distinct
            .iter()
            .zip(timed)
            .filter_map(|(&key, t)| t.map(|t| (key, t)))
            .collect();
'''+'        report(camera.name, &levels, &chosen, &timed);\n'+main[b+len('        report(camera.name, rounds, &levels);\n'):]

rep='''fn percent(part: f64, whole: f64) -> f64 {
    100.0 * part / whole.max(f64::MIN_POSITIVE)
}

/// A level's figures of one kind of region: its share of the families, and the microseconds a
/// family by the processor and with the ground handed over.
struct Row {
    share: f64,
    families: f64,
    cpu: f64,
    left: f64,
}

fn report(
    place: &str,
    levels: &[Vec<Sample>],
    chosen: &[(usize, String, [i32; 3])],
    timed: &BTreeMap<(usize, [i32; 3]), (f64, f64)>,
) {
    let rows: Vec<BTreeMap<&str, Row>> = levels
        .iter()
        .enumerate()
        .map(|(level, samples)| {
            let whole: f64 = samples.iter().map(|s| s.weight).sum();
            let mut rows: BTreeMap<&str, Row> = BTreeMap::new();
            for sample in samples {
                let row = rows.entry(&sample.kind).or_insert(Row {
                    share: 0.0,
                    families: 0.0,
                    cpu: 0.0,
                    left: 0.0,
                });
                row.families += sample.weight;
                row.share += sample.weight / whole;
            }
            for (kind, row) in &mut rows {
                let times: Vec<(f64, f64)> = chosen
                    .iter()
                    .filter(|(l, k, _)| *l == level + 1 && k == kind)
                    .filter_map(|(l, _, r)| timed.get(&(*l, *r)).copied())
                    .collect();
                let n = times.len().max(1) as f64;
                row.cpu = 1e6 * times.iter().map(|t| t.0).sum::<f64>() / n;
                row.left = 1e6 * times.iter().map(|t| t.1).sum::<f64>() / n;
            }
            rows
        })
        .collect();
    // The processor's time of one level, in family-microseconds.
    let seconds = |rows: &BTreeMap<&str, Row>| -> f64 {
        rows.values().map(|r| r.families * r.cpu).sum()
    };
    let all: f64 = rows.iter().map(seconds).sum();
    let taken = |kind: &str| kind.starts_with("taken");
    println!("\\n## {place}\\n");
    println!(
        "| level | samples | regions taken | of them with vines' skin | share of all time | of the level's time in taken regions (upper limit) | of the level's time the GPU saves | us a family, taken regions: processor / with GPU | refusals (share of regions, of time) |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    let (mut upper, mut saved) = (0.0, 0.0);
    for (level, of) in rows.iter().enumerate() {
        let whole = seconds(of);
        let sum = |f: &dyn Fn(&str, &Row) -> f64| of.iter().map(|(k, r)| f(k, r)).sum::<f64>();
        let share = sum(&|k, r| if taken(k) { r.share } else { 0.0 });
        let skin = sum(&|k, r| if k.contains("skin") { r.share } else { 0.0 });
        let families = sum(&|k, r| if taken(k) { r.families } else { 0.0 });
        let cpu = sum(&|k, r| if taken(k) { r.families * r.cpu } else { 0.0 });
        let left = sum(&|k, r| if taken(k) { r.families * r.left } else { 0.0 });
        upper += cpu;
        saved += cpu - left;
        let mut refused: Vec<(&&str, &Row)> = of.iter().filter(|(k, _)| !taken(k)).collect();
        refused.sort_by(|a, b| b.1.share.total_cmp(&a.1.share));
        let refused: Vec<String> = refused
            .iter()
            .map(|(why, r)| {
                format!(
                    "{why} {:.0}% ({:.0}% of time)",
                    100.0 * r.share,
                    percent(r.families * r.cpu, whole)
                )
            })
            .collect();
        println!(
            "| {level} | {} | {:.0}% | {:.0}% | {:.1}% | {:.0}% | {:.0}% | {:.0} / {:.0} | {} |",
            levels[level].len(),
            100.0 * share,
            100.0 * skin,
            percent(whole, all),
            percent(cpu, whole),
            percent(cpu - left, whole),
            cpu / families.max(f64::MIN_POSITIVE),
            left / families.max(f64::MIN_POSITIVE),
            refused.join(", ")
        );
    }
    println!(
        "\\nAll levels: {:.0}% of the time is in taken regions, and the GPU saves {:.0}% of it.",
        percent(upper, all),
        percent(saved, all)
    );
}
'''
open(p,'w').write(head+mid+col+main+rep)
