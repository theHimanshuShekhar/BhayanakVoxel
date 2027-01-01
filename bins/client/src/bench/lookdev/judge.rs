//! `client lookdev judge RUN1 RUN2 --out DIR [--seed N]` (#828): the output folders of two runs of
//! the test set (two versions of the light) become one local page, `DIR/index.html`, on which a
//! person judges them by eye without knowing which is which. RUN1 is the older version. The rules of
//! judging are #819's. Test tooling only: nothing in the game uses it.
//!
//! The page is `judge.html` with the data of this run put in it. Media are copied to
//! `DIR/judge-media` under names that say only the item's number and the side (A, B or the
//! Reference), with their metadata left out ([`strip_png`], [`strip_mp4`]). Which run is which side,
//! and every score and time, is in the page as [`encode`]d text: not readable at a glance, which is
//! all it is for.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::{Deserialize, Serialize};

const USAGE: &str = "usage: client lookdev judge RUN1 RUN2 --out DIR [--seed N]\n  \
RUN1 and RUN2 are the output folders of two runs of the test set; RUN1 is the older version\n  \
--out: where index.html and judge-media/ are written; open index.html by double-click\n  \
--seed: the draw of which version is A and which is B in each item (a new one if not given);\n  \
the same seed and the same runs give the same page";

/// The page, with [`DATA_MARK`] where the run's data goes.
const PAGE: &str = include_str!("judge.html");
const DATA_MARK: &str = "__JUDGE_DATA__";

/// The folder of the copied media, and the file in it that says this command made it, so that a
/// second run into the same `--out` may remove it.
const MEDIA: &str = "judge-media";
const MEDIA_MARK: &str = ".judge";

/// The scenes whose FLIP must not be over [`FLIP_LIMIT`] (#819): the seven simple gated ones.
const GATED: [&str; 7] = [
    "golden",
    "sun",
    "pit",
    "room",
    "water_shore",
    "water_open",
    "glossy",
];
const FLIP_LIMIT: f64 = 0.05;
/// The score names that are FLIP's mean against the Reference.
const FLIP_NAMES: [&str; 2] = ["flip", "flip_mean"];
/// A score is flagged where the newer version's is more than this share worse (all lower is better).
const WORSE: f64 = 0.05;

pub(super) fn main(args: impl IntoIterator<Item = String>) -> ExitCode {
    let options = match parse(args) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    match build(&options) {
        Ok(built) => {
            eprintln!(
                "wrote {} ({} items, seed {}: --seed {} makes the same page again)",
                built.page.display(),
                built.items,
                options.seed,
                options.seed
            );
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

#[derive(Debug)]
struct Options {
    older: PathBuf,
    newer: PathBuf,
    out: PathBuf,
    seed: u64,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let (mut runs, mut out, mut seed) = (Vec::new(), None, None);
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{arg} needs {what}\n{USAGE}"));
        match arg.as_str() {
            "--out" => out = Some(PathBuf::from(value("a directory")?)),
            "--seed" => {
                seed = Some(
                    value("a whole number")?
                        .parse::<u64>()
                        .map_err(|_| format!("--seed is a whole number\n{USAGE}"))?,
                );
            }
            "--help" | "-h" => return Err(USAGE.to_string()),
            other if other.starts_with('-') => {
                return Err(format!("unknown argument {other}\n{USAGE}"));
            }
            _ => runs.push(PathBuf::from(&arg)),
        }
    }
    let [older, newer] = <[PathBuf; 2]>::try_from(runs)
        .map_err(|_| format!("two run folders are needed\n{USAGE}"))?;
    let out = out.ok_or(format!("--out is required\n{USAGE}"))?;
    let seed = seed.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64)
            % 1_000_000_000
    });
    Ok(Options {
        older,
        newer,
        out,
        seed,
    })
}

#[derive(Debug, Deserialize)]
struct RunFile {
    label: String,
    commit: String,
    adapter: String,
    size: [u32; 2],
    stills: Vec<String>,
    clips: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Scores {
    #[serde(default)]
    title: String,
    #[serde(default)]
    scores: BTreeMap<String, Option<f64>>,
    #[serde(default)]
    times_ms: BTreeMap<String, Option<f64>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Why {
    /// More than [`WORSE`] worse than the older version.
    Worse,
    /// The older version has a number and the newer has none.
    NoNumber,
    /// A gated scene's FLIP is over [`FLIP_LIMIT`].
    OverLimit,
    /// A gated scene has no FLIP number to hold to the limit.
    NoFlip,
}

#[derive(Debug, PartialEq, Serialize)]
struct Flag {
    score: String,
    why: Why,
    older: Option<f64>,
    newer: Option<f64>,
}

/// What puts a view in front of the person: every score of `newer` that is clearly worse than
/// `older`'s, and in a gated scene the FLIP limit.
fn flags(
    name: &str,
    older: &BTreeMap<String, Option<f64>>,
    newer: &BTreeMap<String, Option<f64>>,
) -> Vec<Flag> {
    let mut found = Vec::new();
    for (score, old) in older {
        let Some(old) = *old else { continue };
        let new = newer.get(score).copied().flatten();
        // The factor keeps an exact 5% out of the flags whatever the rounding.
        let why = match new {
            None => Why::NoNumber,
            Some(new) if new - old > WORSE * old.abs() * (1.0 + 1e-9) => Why::Worse,
            Some(_) => continue,
        };
        found.push(Flag {
            score: score.clone(),
            why,
            older: Some(old),
            newer: new,
        });
    }
    if GATED.contains(&name) {
        let mut seen = false;
        for (score, new) in newer {
            let is_flip = FLIP_NAMES.iter().any(|f| score.eq_ignore_ascii_case(f));
            let (true, Some(new)) = (is_flip, *new) else {
                continue;
            };
            seen = true;
            if new > FLIP_LIMIT {
                found.push(Flag {
                    score: score.clone(),
                    why: Why::OverLimit,
                    older: older.get(score).copied().flatten(),
                    newer: Some(new),
                });
            }
        }
        if !seen {
            found.push(Flag {
                score: "flip".to_string(),
                why: Why::NoFlip,
                older: None,
                newer: None,
            });
        }
    }
    found
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |hash, &b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

/// Whether side A of this item is the older version: a draw of its own for each item, from the seed
/// and the item.
fn a_is_older(seed: u64, clip: bool, name: &str) -> bool {
    let item = fnv1a(name.as_bytes()) ^ u64::from(clip);
    splitmix64(splitmix64(seed) ^ item) >> 63 == 0
}

/// Text that cannot be read at a glance: each byte with its bits flipped, in hex. The page decodes
/// it after the last item. It is not security.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for byte in text.bytes() {
        let _ = write!(out, "{:02x}", byte ^ 0x5A);
    }
    out
}

/// JSON that can sit inside a `<script>` element: nothing in it can end the element or a line of
/// script, and it is still the same JSON.
fn script_safe(json: &str) -> String {
    json.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// A PNG with only the chunks that the picture and its colours need: no text, no time, no EXIF.
fn strip_png(data: &[u8]) -> Result<Vec<u8>, &'static str> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    const KEEP: [&[u8]; 11] = [
        b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"cHRM", b"gAMA", b"iCCP", b"sBIT", b"sRGB",
        b"cICP",
    ];
    if !data.starts_with(SIGNATURE) {
        return Err("not a PNG");
    }
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(SIGNATURE);
    let mut at = SIGNATURE.len();
    while at < data.len() {
        let head = data.get(at..at + 8).ok_or("a PNG cut short")?;
        let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let chunk = length
            .checked_add(12)
            .and_then(|n| data.get(at..at.checked_add(n)?))
            .ok_or("a PNG cut short")?;
        if KEEP.contains(&&head[4..8]) {
            out.extend_from_slice(chunk);
        }
        at += chunk.len();
        if &head[4..8] == b"IEND" {
            return Ok(out);
        }
    }
    Err("a PNG cut short")
}

/// The width and height in a PNG's header.
fn png_size(data: &[u8]) -> Option<[u32; 2]> {
    let header = data.get(12..24)?;
    if &header[..4] != b"IHDR" {
        return None;
    }
    let number = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().expect("4 bytes"));
    Some([number(4), number(8)])
}

/// Takes the metadata out of an MP4 in place: the boxes that hold tags become `free` boxes of
/// zeros, and the creation and modification times become zero. No box moves or changes size, so the
/// offsets into the media stay right.
fn strip_mp4(data: &mut [u8]) -> Result<(), &'static str> {
    let mut at = 0;
    while at < data.len() {
        let head = data.get(at..at + 8).ok_or("an MP4 cut short")?;
        let short = u32::from_be_bytes(head[..4].try_into().expect("4 bytes"));
        let kind: [u8; 4] = head[4..8].try_into().expect("4 bytes");
        let (header, size) = match short {
            0 => (8, (data.len() - at) as u64),
            1 => {
                let long = data.get(at + 8..at + 16).ok_or("an MP4 cut short")?;
                (16, u64::from_be_bytes(long.try_into().expect("8 bytes")))
            }
            n => (8, u64::from(n)),
        };
        let end = usize::try_from(size)
            .ok()
            .filter(|&n| n >= header)
            .and_then(|n| at.checked_add(n))
            .filter(|&end| end <= data.len())
            .ok_or("an MP4 box of a wrong size")?;
        let body = &mut data[at + header..end];
        match &kind {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"moof" | b"traf" | b"mvex" => {
                strip_mp4(body)?;
            }
            b"mvhd" | b"tkhd" | b"mdhd" => {
                // A version byte and three of flags, then the two times, 4 or 8 bytes each.
                let times = if body.first() == Some(&1) { 16 } else { 8 };
                body.get_mut(4..4 + times)
                    .ok_or("an MP4 box of a wrong size")?
                    .fill(0);
            }
            b"udta" | b"meta" | b"uuid" => {
                body.fill(0);
                data[at + 4..at + 8].copy_from_slice(b"free");
            }
            _ => {}
        }
        at = end;
    }
    Ok(())
}

/// One file to copy without its metadata.
struct Job {
    from: PathBuf,
    to: PathBuf,
    /// The item it belongs to, as it is said in an error.
    item: usize,
    /// A file that should hold the same picture: whether it does is reported.
    same_as: Option<PathBuf>,
}

struct Copied {
    size: Option<[u32; 2]>,
    differs: bool,
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// The bytes of a file without its metadata, and a PNG's size.
fn stripped(path: &Path) -> Result<(Vec<u8>, Option<[u32; 2]>), String> {
    let mut data = read(path)?;
    let bad = |e: &str| format!("{}: {e}", path.display());
    if path.extension().is_some_and(|e| e == "mp4") {
        strip_mp4(&mut data).map_err(bad)?;
        Ok((data, None))
    } else {
        let data = strip_png(&data).map_err(bad)?;
        let size = png_size(&data).ok_or_else(|| bad("a PNG with no header"))?;
        Ok((data, Some(size)))
    }
}

/// A file written anew, so that it carries no time or name of the run's file.
fn copy(job: &Job) -> Result<Copied, String> {
    let (data, size) = stripped(&job.from)?;
    std::fs::write(&job.to, &data)
        .map_err(|e| format!("cannot write {}: {e}", job.to.display()))?;
    let differs = match &job.same_as {
        Some(other) => stripped(other)?.0 != data,
        None => false,
    };
    Ok(Copied { size, differs })
}

fn read_run(dir: &Path) -> Result<RunFile, String> {
    let path = dir.join("run.json");
    let bad = |e: serde_json::Error| format!("{}: {e}", path.display());
    let value: serde_json::Value = serde_json::from_slice(&read(&path)?).map_err(bad)?;
    match value.get("format").and_then(serde_json::Value::as_u64) {
        Some(1) => {}
        _ => {
            return Err(format!(
                "{}: format is {}, and only format 1 is known",
                path.display(),
                value
                    .get("format")
                    .map_or("missing".to_string(), ToString::to_string)
            ));
        }
    }
    let run: RunFile = serde_json::from_value(value).map_err(bad)?;
    for (kind, names) in [("still", &run.stills), ("clip", &run.clips)] {
        for (i, name) in names.iter().enumerate() {
            // A name is a folder's name, and must not lead out of the run.
            if name.is_empty()
                || name == "."
                || name == ".."
                || name.contains(['/', '\\', ':', '\0'])
            {
                return Err(format!(
                    "{}: {kind} {name:?} is not a folder name",
                    path.display()
                ));
            }
            if names[..i].contains(name) {
                return Err(format!(
                    "{}: {kind} {name:?} is listed twice",
                    path.display()
                ));
            }
        }
    }
    Ok(run)
}

fn read_scores(dir: &Path) -> Result<Scores, String> {
    let path = dir.join("scores.json");
    serde_json::from_slice(&read(&path)?).map_err(|e| format!("{}: {e}", path.display()))
}

/// The frame numbers of the `NNNNNN.png` files in `dir`, in order.
fn frame_numbers(dir: &Path) -> Result<Vec<u32>, String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    let mut frames = Vec::new();
    for entry in entries {
        let name = entry
            .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
            .file_name();
        let Some(stem) = name.to_str().and_then(|n| n.strip_suffix(".png")) else {
            continue;
        };
        if stem.len() == 6 && stem.bytes().all(|b| b.is_ascii_digit()) {
            frames.push(stem.parse().expect("six digits"));
        }
    }
    frames.sort_unstable();
    Ok(frames)
}

fn frame_file(frame: u32) -> String {
    format!("{frame:06}.png")
}

/// The items both runs have, and an error that names every one that only one of them has.
fn same_items(older: &RunFile, newer: &RunFile, dirs: [&Path; 2]) -> Result<(), String> {
    let mut missing = Vec::new();
    for (kind, old, new) in [
        ("still", &older.stills, &newer.stills),
        ("clip", &older.clips, &newer.clips),
    ] {
        for (have, lack, dir) in [(old, new, dirs[0]), (new, old, dirs[1])] {
            for name in have.iter().filter(|n| !lack.contains(n)) {
                missing.push(format!("{kind} {name:?} is only in {}", dir.display()));
            }
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the two runs do not have the same items:\n  {}",
            missing.join("\n  ")
        ))
    }
}

/// What the page needs of one item, before the last item is judged.
#[derive(Serialize)]
struct Shown {
    clip: bool,
    title: String,
    /// The picture (a still), or the folder of frames (a clip), for each side and the Reference.
    a: String,
    b: String,
    r: String,
    width: u32,
    height: u32,
    frames: u32,
    /// The frames of a clip that have a Reference.
    refs: Vec<u32>,
    /// Whether `a.mp4` and `b.mp4` are there.
    video: bool,
}

/// What is told only after the last item.
#[derive(Serialize)]
struct Hidden {
    name: String,
    a_is_older: bool,
    older: Scores,
    newer: Scores,
    flags: Vec<Flag>,
    reference_differs: bool,
}

#[derive(Serialize)]
struct Key<'a> {
    seed: u64,
    /// The older run, then the newer.
    runs: [KeyRun<'a>; 2],
    items: Vec<Hidden>,
}

#[derive(Serialize)]
struct KeyRun<'a> {
    label: &'a str,
    commit: &'a str,
    adapter: &'a str,
}

impl<'a> From<&'a RunFile> for KeyRun<'a> {
    fn from(run: &'a RunFile) -> Self {
        Self {
            label: &run.label,
            commit: &run.commit,
            adapter: &run.adapter,
        }
    }
}

#[derive(Serialize)]
struct Data {
    /// Tells this page's saved progress from any other page's.
    id: String,
    items: Vec<Shown>,
    key: String,
}

#[derive(Debug)]
struct Built {
    page: PathBuf,
    items: usize,
}

/// The media folder, empty. One that this command did not make is not removed.
fn fresh_media(out: &Path) -> Result<PathBuf, String> {
    let media = out.join(MEDIA);
    let said = |e: std::io::Error| format!("{}: {e}", media.display());
    if media.exists() {
        if !media.join(MEDIA_MARK).is_file() {
            return Err(format!(
                "{} is there and this command did not make it: give another --out",
                media.display()
            ));
        }
        std::fs::remove_dir_all(&media).map_err(said)?;
    }
    std::fs::create_dir_all(&media).map_err(said)?;
    std::fs::write(media.join(MEDIA_MARK), "").map_err(said)?;
    Ok(media)
}

/// One item as it was found in the two runs, and what is to be copied for it.
struct Planned {
    shown: Shown,
    hidden: Hidden,
}

fn plan_item(
    options: &Options,
    clip: bool,
    name: &str,
    number: usize,
    media: &Path,
    copies: &mut Vec<Job>,
) -> Result<Planned, String> {
    let (kind, folder) = if clip {
        ("clip", "clips")
    } else {
        ("still", "stills")
    };
    let item = number - 1;
    let older_dir = options.older.join(folder).join(name);
    let newer_dir = options.newer.join(folder).join(name);
    for dir in [&older_dir, &newer_dir] {
        if !dir.is_dir() {
            return Err(format!(
                "{kind} {name:?} is listed, but {} is not there",
                dir.display()
            ));
        }
    }
    let older = read_scores(&older_dir)?;
    let newer = read_scores(&newer_dir)?;
    let a_old = a_is_older(options.seed, clip, name);
    let (a_dir, b_dir) = if a_old {
        (&older_dir, &newer_dir)
    } else {
        (&newer_dir, &older_dir)
    };
    let [a, b, r] = ["a", "b", "r"].map(|side| format!("{number:02}{side}"));
    let (mut frames, mut refs, mut video) = (1, Vec::new(), false);
    let mut add = |from: PathBuf, to: String, same_as: Option<PathBuf>| {
        copies.push(Job {
            from,
            to: media.join(to),
            item,
            same_as,
        });
    };
    let (a, b, r) = if clip {
        let older_frames = frame_numbers(&older_dir.join("frames"))?;
        let newer_frames = frame_numbers(&newer_dir.join("frames"))?;
        if older_frames.is_empty()
            || older_frames.iter().zip(0..).any(|(&f, i)| f != i)
            || older_frames != newer_frames
        {
            return Err(format!(
                "clip {name:?}: the frames must be 000000.png and on with none left out, and as many \
                 in both runs (here {} and {})",
                older_frames.len(),
                newer_frames.len()
            ));
        }
        frames = older_frames.len() as u32;
        refs = frame_numbers(&older_dir.join("reference"))?;
        let newer_refs = frame_numbers(&newer_dir.join("reference"))?;
        if refs != newer_refs || refs.iter().any(|&f| f >= frames) {
            return Err(format!(
                "clip {name:?}: the Reference frames of the two runs are not the same frames of the \
                 clip ({refs:?} and {newer_refs:?})"
            ));
        }
        // Both or neither: a video on one side only would tell the sides apart.
        video = older_dir.join("clip.mp4").is_file() && newer_dir.join("clip.mp4").is_file();
        for (side, dir) in [(&a, a_dir), (&b, b_dir)] {
            for &f in &older_frames {
                let file = frame_file(f);
                add(
                    dir.join("frames").join(&file),
                    format!("{side}/{file}"),
                    None,
                );
            }
            if video {
                add(dir.join("clip.mp4"), format!("{side}.mp4"), None);
            }
        }
        for &f in &refs {
            let file = frame_file(f);
            add(
                older_dir.join("reference").join(&file),
                format!("{r}/{file}"),
                Some(newer_dir.join("reference").join(&file)),
            );
        }
        (a, b, r)
    } else {
        let [a, b, r] = [a, b, r].map(|side| format!("{side}.png"));
        add(a_dir.join("primary.png"), a.clone(), None);
        add(b_dir.join("primary.png"), b.clone(), None);
        add(
            older_dir.join("reference.png"),
            r.clone(),
            Some(newer_dir.join("reference.png")),
        );
        (a, b, r)
    };
    let shown_path = |p: String| format!("{MEDIA}/{p}");
    let title = if older.title.is_empty() {
        name.to_string()
    } else {
        older.title.clone()
    };
    Ok(Planned {
        shown: Shown {
            clip,
            title,
            a: shown_path(a),
            b: shown_path(b),
            r: shown_path(r),
            width: 0,
            height: 0,
            frames,
            refs,
            video,
        },
        hidden: Hidden {
            name: name.to_string(),
            a_is_older: a_old,
            flags: flags(name, &older.scores, &newer.scores),
            older,
            newer,
            reference_differs: false,
        },
    })
}

fn build(options: &Options) -> Result<Built, String> {
    let older = read_run(&options.older)?;
    let newer = read_run(&options.newer)?;
    if older.size != newer.size {
        return Err(format!(
            "the two runs are of different sizes: {} is {}x{} and {} is {}x{}",
            options.older.display(),
            older.size[0],
            older.size[1],
            options.newer.display(),
            newer.size[0],
            newer.size[1]
        ));
    }
    same_items(&older, &newer, [&options.older, &options.newer])?;
    let names: Vec<(bool, &String)> = older
        .stills
        .iter()
        .map(|n| (false, n))
        .chain(older.clips.iter().map(|n| (true, n)))
        .collect();
    if names.is_empty() {
        return Err("the runs list no stills and no clips".to_string());
    }

    std::fs::create_dir_all(&options.out)
        .map_err(|e| format!("cannot make {}: {e}", options.out.display()))?;
    let media = fresh_media(&options.out)?;
    let mut copies = Vec::new();
    let mut planned = Vec::with_capacity(names.len());
    for (i, &(clip, name)) in names.iter().enumerate() {
        planned.push(plan_item(options, clip, name, i + 1, &media, &mut copies)?);
    }
    for dir in copies.iter().filter_map(|c| c.to.parent()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    }
    // One file a piece: a clip's files are far larger than a still's, and each thread holds one.
    let copied = machine::par_map(&copies, 1, machine::bulk_threads(), copy);

    // The first picture of each item: every other one of it must be of its size.
    let mut sizes: Vec<Option<([u32; 2], &Path)>> = vec![None; planned.len()];
    for (job, done) in copies.iter().zip(copied) {
        let done = done?;
        let item = &mut planned[job.item];
        item.hidden.reference_differs |= done.differs;
        let Some(size) = done.size else { continue };
        let (first, from) = *sizes[job.item].get_or_insert((size, &job.from));
        if first != size {
            return Err(format!(
                "{:?}: its pictures are of different sizes: {} is {}x{} and {} is {}x{}",
                item.hidden.name,
                from.display(),
                first[0],
                first[1],
                job.from.display(),
                size[0],
                size[1]
            ));
        }
    }

    let (mut items, mut hidden) = (Vec::new(), Vec::new());
    for (mut item, size) in planned.into_iter().zip(sizes) {
        [item.shown.width, item.shown.height] = size.expect("every item has a picture").0;
        items.push(item.shown);
        hidden.push(item.hidden);
    }
    let key = serde_json::to_string(&Key {
        seed: options.seed,
        runs: [KeyRun::from(&older), KeyRun::from(&newer)],
        items: hidden,
    })
    .map_err(|e| e.to_string())?;
    let data = Data {
        id: format!("{:016x}", fnv1a(key.as_bytes())),
        key: encode(&key),
        items,
    };
    let data = serde_json::to_string(&data).map_err(|e| e.to_string())?;
    let page = options.out.join("index.html");
    std::fs::write(&page, PAGE.replacen(DATA_MARK, &script_safe(&data), 1))
        .map_err(|e| format!("cannot write {}: {e}", page.display()))?;
    Ok(Built {
        page,
        items: names.len(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::bench::write_png;

    /// A folder of its own under the temporary one, removed when dropped.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("judge-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What a made-up run holds.
    struct Made {
        label: &'static str,
        commit: &'static str,
        adapter: &'static str,
        stills: Vec<&'static str>,
        clips: Vec<&'static str>,
        title: &'static str,
        flip: f64,
        shade: u8,
        video: bool,
    }

    fn made(label: &'static str, commit: &'static str, flip: f64, shade: u8) -> Made {
        Made {
            label,
            commit,
            adapter: "MadeUpAdapterXYZ",
            stills: vec!["meadow_noon", "golden"],
            clips: vec!["walk"],
            title: "A view",
            flip,
            shade,
            video: false,
        }
    }

    fn picture(path: &Path, shade: u8, size: [u32; 2]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let image = render::Image {
            width: size[0],
            height: size[1],
            rgba: [shade, shade, shade, 255].repeat((size[0] * size[1]) as usize),
        };
        write_png(path, &image).unwrap();
    }

    fn write_json(path: &Path, value: &Value) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, value.to_string()).unwrap();
    }

    fn box_of(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut all = (body.len() as u32 + 8).to_be_bytes().to_vec();
        all.extend_from_slice(kind);
        all.extend_from_slice(body);
        all
    }

    /// The shape of an MP4 with the label in its tags.
    fn video(label: &str) -> Vec<u8> {
        let mvhd = box_of(b"mvhd", &[0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 9, 9]);
        let udta = box_of(b"udta", label.as_bytes());
        let mut file = box_of(b"ftyp", b"isom");
        file.extend(box_of(b"moov", &[mvhd, udta].concat()));
        file.extend(box_of(b"mdat", b"media"));
        file
    }

    fn write_run(dir: &Path, run: &Made) {
        write_json(
            &dir.join("run.json"),
            &json!({"format": 1, "label": run.label, "commit": run.commit,
                "adapter": run.adapter, "size": [8, 4], "stills": run.stills,
                "clips": run.clips}),
        );
        let scores = |name: &str| {
            json!({"name": name, "title": run.title,
                "scores": {"flip": run.flip, "flicker": null},
                "times_ms": {"bounce": run.flip * 100.0}})
        };
        for name in &run.stills {
            let item = dir.join("stills").join(name);
            write_json(&item.join("scores.json"), &scores(name));
            picture(&item.join("primary.png"), run.shade, [8, 4]);
            picture(&item.join("reference.png"), 200, [8, 4]);
        }
        for name in &run.clips {
            let item = dir.join("clips").join(name);
            write_json(&item.join("scores.json"), &scores(name));
            for f in 0..6 {
                picture(&item.join("frames").join(frame_file(f)), run.shade, [8, 4]);
            }
            for f in [0, 3] {
                picture(&item.join("reference").join(frame_file(f)), 200, [8, 4]);
            }
            if run.video {
                std::fs::write(item.join("clip.mp4"), video(run.label)).unwrap();
            }
        }
    }

    fn two_runs(temp: &Temp, older: &Made, newer: &Made) -> Options {
        let options = Options {
            older: temp.0.join("secretrunone"),
            newer: temp.0.join("secretruntwo"),
            out: temp.0.join("page"),
            seed: 7,
        };
        write_run(&options.older, older);
        write_run(&options.newer, newer);
        options
    }

    fn files(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files(&path, found);
            } else {
                found.push(path);
            }
        }
    }

    fn data_of(page: &str) -> Value {
        let start = page.find("id=\"data\">").unwrap() + "id=\"data\">".len();
        let end = start + page[start..].find("</script>").unwrap();
        serde_json::from_str(&page[start..end]).unwrap()
    }

    fn key_of(page: &str) -> Value {
        let hex = data_of(page)["key"].as_str().unwrap().to_string();
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap() ^ 0x5A)
            .collect();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn page_of(options: &Options) -> String {
        std::fs::read_to_string(build(options).unwrap().page).unwrap()
    }

    #[test]
    fn the_order_is_drawn_for_each_item_and_by_the_seed() {
        let names: Vec<String> = (0..40).map(|i| format!("view{i}")).collect();
        let draw =
            |seed: u64| -> Vec<bool> { names.iter().map(|n| a_is_older(seed, false, n)).collect() };
        assert_eq!(draw(1), draw(1));
        assert_ne!(draw(1), draw(2));
        assert!(draw(1).contains(&true) && draw(1).contains(&false));
        // A still and a clip of one name are two items.
        assert!(
            names
                .iter()
                .any(|n| a_is_older(1, false, n) != a_is_older(1, true, n))
        );
    }

    #[test]
    fn the_same_seed_gives_the_same_page_and_the_sides_follow_the_draw() {
        let temp = Temp::new("seed");
        let mut options = two_runs(
            &temp,
            &made("oldlabel", "aaa111", 0.25, 10),
            &made("newlabel", "bbb222", 0.25, 90),
        );
        let first = page_of(&options);
        assert_eq!(page_of(&options), first);
        for seed in 0..8 {
            options.seed = seed;
            let page = page_of(&options);
            let (data, key) = (data_of(&page), key_of(&page));
            for (shown, hidden) in data["items"]
                .as_array()
                .unwrap()
                .iter()
                .zip(key["items"].as_array().unwrap())
            {
                if shown["clip"] == true {
                    continue;
                }
                let a = read(&options.out.join(shown["a"].as_str().unwrap())).unwrap();
                let run = if hidden["a_is_older"] == true {
                    &options.older
                } else {
                    &options.newer
                };
                let name = hidden["name"].as_str().unwrap();
                let want = stripped(&run.join("stills").join(name).join("primary.png")).unwrap();
                assert_eq!(a, want.0, "seed {seed}, {name}");
            }
        }
    }

    #[test]
    fn nothing_in_the_page_or_the_file_names_says_which_version_is_which() {
        let temp = Temp::new("blind");
        let mut older = made("LabelOfOlder", "c0ffee11", 0.123_456_7, 10);
        let mut newer = made("LabelOfNewer", "deadbee2", 0.765_432_1, 90);
        (older.video, newer.video) = (true, true);
        let options = two_runs(&temp, &older, &newer);
        let page = page_of(&options);
        let mut written = Vec::new();
        files(&options.out, &mut written);
        assert!(written.len() > 10);
        let secrets = [
            "LabelOf",
            "c0ffee11",
            "deadbee2",
            "MadeUpAdapter",
            "secretrun",
            "1234567",
            "7654321",
        ];
        for secret in secrets {
            assert!(!page.contains(secret), "the page says {secret}");
            for file in &written {
                let name = file.strip_prefix(&options.out).unwrap().to_string_lossy();
                assert!(!name.contains(secret), "{name}");
                if file.extension().is_some_and(|e| e != "html") {
                    let data = std::fs::read(file).unwrap();
                    let held = data.windows(secret.len()).any(|w| w == secret.as_bytes());
                    assert!(!held, "{name} holds {secret}");
                }
            }
        }
        // It is all there after the last item.
        let key = key_of(&page);
        assert_eq!(key["runs"][0]["label"], "LabelOfOlder");
        assert_eq!(key["runs"][1]["commit"], "deadbee2");
        assert_eq!(key["items"][0]["older"]["scores"]["flip"], 0.123_456_7);
        let bounce = key["items"][0]["newer"]["times_ms"]["bounce"]
            .as_f64()
            .unwrap();
        assert!((bounce - 76.543_21).abs() < 1e-9, "{bounce}");
    }

    #[test]
    fn a_video_is_used_only_when_both_runs_have_it() {
        let temp = Temp::new("video");
        let mut older = made("a", "1", 0.1, 10);
        older.video = true;
        let options = two_runs(&temp, &older, &made("b", "2", 0.1, 90));
        let data = data_of(&page_of(&options));
        assert_eq!(data["items"][2]["video"], false);
        assert_eq!(data["items"][2]["frames"], 6);
        assert_eq!(data["items"][2]["refs"], json!([0, 3]));
        let mut written = Vec::new();
        files(&options.out, &mut written);
        assert!(
            !written
                .iter()
                .any(|f| f.extension().is_some_and(|e| e == "mp4"))
        );
    }

    #[test]
    fn metadata_is_left_out_of_the_copies() {
        let mut mp4 = video("TheLabel");
        let length = mp4.len();
        strip_mp4(&mut mp4).unwrap();
        assert_eq!(mp4.len(), length);
        assert!(!mp4.windows(8).any(|w| w == b"TheLabel"));
        assert!(!mp4.windows(4).any(|w| w == [1, 2, 3, 4]));
        assert!(mp4.windows(5).any(|w| w == b"media"));
        assert!(strip_mp4(&mut mp4[..length - 3].to_vec()).is_err());

        let temp = Temp::new("meta");
        let path = temp.0.join("a.png");
        picture(&path, 5, [8, 4]);
        let plain = std::fs::read(&path).unwrap();
        // A text chunk before the end. Its checksum is not read.
        let mut tagged = plain[..plain.len() - 12].to_vec();
        tagged.extend_from_slice(&[0, 0, 0, 8]);
        tagged.extend_from_slice(b"tEXtTheLabel\0\0\0\0");
        tagged.extend_from_slice(&plain[plain.len() - 12..]);
        assert_eq!(strip_png(&tagged).unwrap(), strip_png(&plain).unwrap());
        assert_eq!(png_size(&plain), Some([8, 4]));
        assert!(strip_png(&plain[..plain.len() - 4]).is_err());
    }

    #[test]
    fn an_item_of_one_run_only_and_a_wrong_format_or_size_are_named() {
        let temp = Temp::new("missing");
        let older = made("a", "1", 0.1, 10);
        let mut newer = made("b", "2", 0.1, 90);
        newer.stills = vec!["meadow_noon", "only_here"];
        let options = two_runs(&temp, &older, &newer);
        let error = build(&options).unwrap_err();
        assert!(error.contains("still \"golden\" is only in"), "{error}");
        assert!(error.contains("still \"only_here\" is only in"), "{error}");

        let temp = Temp::new("format");
        let options = two_runs(&temp, &older, &made("b", "2", 0.1, 90));
        let run = options.newer.join("run.json");
        let mut value: Value = serde_json::from_slice(&std::fs::read(&run).unwrap()).unwrap();
        value["format"] = json!(2);
        write_json(&run, &value);
        let error = build(&options).unwrap_err();
        assert!(error.contains("format is 2"), "{error}");
        value["format"] = json!(1);
        value["size"] = json!([16, 4]);
        write_json(&run, &value);
        let error = build(&options).unwrap_err();
        assert!(error.contains("different sizes"), "{error}");
        value["size"] = json!([8, 4]);
        write_json(&run, &value);
        picture(&options.newer.join("stills/golden/primary.png"), 3, [4, 4]);
        let error = build(&options).unwrap_err();
        assert!(error.contains("golden") && error.contains("4x4"), "{error}");
        std::fs::remove_file(options.newer.join("stills/golden/primary.png")).unwrap();
        let error = build(&options).unwrap_err();
        assert!(error.contains("primary.png"), "{error}");

        value["stills"] = json!(["../golden"]);
        write_json(&run, &value);
        let error = build(&options).unwrap_err();
        assert!(error.contains("not a folder name"), "{error}");
    }

    #[test]
    fn a_media_folder_that_this_command_did_not_make_is_kept() {
        let temp = Temp::new("keep");
        let options = two_runs(&temp, &made("a", "1", 0.1, 10), &made("b", "2", 0.1, 90));
        let theirs = options.out.join(MEDIA).join("theirs.txt");
        std::fs::create_dir_all(theirs.parent().unwrap()).unwrap();
        std::fs::write(&theirs, "x").unwrap();
        assert!(build(&options).is_err());
        assert!(theirs.is_file());
    }

    #[test]
    fn text_from_the_files_cannot_leave_its_place_in_the_page() {
        let temp = Temp::new("escape");
        let mut older = made("a", "1", 0.1, 10);
        older.title = "</script><img src=x onerror=alert(1)> & \u{2028}";
        let options = two_runs(&temp, &older, &made("b", "2", 0.1, 90));
        let page = page_of(&options);
        assert!(!page.contains("<img src=x"));
        assert_eq!(
            page.matches("</script>").count(),
            PAGE.matches("</script>").count()
        );
        assert!(!page.contains('\u{2028}'));
        assert_eq!(data_of(&page)["items"][0]["title"], older.title);
        // The page puts text in as text, never as markup.
        assert!(!PAGE.contains("innerHTML"));
    }

    fn one(score: Option<f64>) -> BTreeMap<String, Option<f64>> {
        BTreeMap::from([("s".to_string(), score)])
    }

    fn why(name: &str, older: Option<f64>, newer: Option<f64>) -> Vec<Why> {
        flags(name, &one(older), &one(newer))
            .iter()
            .map(|f| f.why)
            .collect()
    }

    #[test]
    fn a_score_more_than_five_per_cent_worse_is_flagged() {
        assert_eq!(why("v", Some(0.1), Some(0.105)), []);
        assert_eq!(why("v", Some(100.0), Some(105.0)), []);
        assert_eq!(why("v", Some(0.1), Some(0.1051)), [Why::Worse]);
        assert_eq!(why("v", Some(0.1), Some(0.01)), []);
        assert_eq!(why("v", Some(0.0), Some(0.0)), []);
        assert_eq!(why("v", Some(0.0), Some(0.001)), [Why::Worse]);
        assert_eq!(why("v", Some(0.1), Some(0.0)), []);
        assert_eq!(why("v", None, None), []);
        assert_eq!(why("v", None, Some(3.0)), []);
        assert_eq!(why("v", Some(3.0), None), [Why::NoNumber]);
        assert_eq!(
            flags("v", &one(Some(1.0)), &BTreeMap::new())[0].why,
            Why::NoNumber
        );
    }

    #[test]
    fn the_flip_limit_is_for_the_seven_gated_scenes_only() {
        let flip = |v: f64| BTreeMap::from([("flip".to_string(), Some(v))]);
        for name in GATED {
            let found = flags(name, &flip(0.06), &flip(0.06));
            assert_eq!(found.len(), 1, "{name}");
            assert_eq!(found[0].why, Why::OverLimit);
            assert_eq!(flags(name, &flip(0.05), &flip(0.05)), []);
        }
        assert_eq!(flags("meadow_noon", &flip(0.2), &flip(0.2)), []);
        let found = flags("golden", &one(Some(1.0)), &one(Some(1.0)));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].why, Why::NoFlip);
    }

    #[test]
    fn the_arguments_are_two_runs_and_a_folder() {
        let args = |line: &str| parse(line.split(' ').map(str::to_string));
        let options = args("one two --out page --seed 12").unwrap();
        assert_eq!(options.seed, 12);
        assert_eq!(options.newer, PathBuf::from("two"));
        assert!(args("one --out page").is_err());
        assert!(args("one two").is_err());
        assert!(args("one two --out page --seed x").is_err());
    }
}
