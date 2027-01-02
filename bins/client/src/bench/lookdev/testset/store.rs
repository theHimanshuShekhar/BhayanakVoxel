//! The kept References of the light test set (#828). A Reference takes most of a run's time, so
//! each is written down as soon as it is drawn, and found again by what it was drawn from.
//!
//! An entry is two files: `<name>.ref`, the Reference's mean before exposure and tone mapping
//! ([`ReferenceMean`]), and `<name>.json`, what it was drawn from (its key) with the data's length
//! and checksum. Both are written under another name and then renamed, the JSON last, so a run that
//! is stopped leaves no half entry. No entry is ever deleted.

use std::collections::BTreeMap;
use std::error::Error;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use render::{Camera, MEAN_TEXEL_BYTES, Offscreen, ReferenceMean, fnv1a};
use serde::{Deserialize, Serialize};

const FORMAT: u32 = 1;

/// What a Reference is drawn from that the renderer does not know.
#[derive(Clone, Debug)]
pub struct Facts {
    /// `still NAME`, or `clip NAME frame F`.
    pub item: String,
    /// The built scene or the place it is drawn in.
    pub ground: String,
    /// The World clock's time of day, where one is set, and the date.
    pub time: Option<f64>,
    pub date: u32,
    /// Of a place of the Planet: the world generator's version.
    pub generator: Option<u32>,
    /// The hashes of the Voxels and the water held, with every Edit, lamp and moving block.
    pub voxels: u64,
    pub water: u64,
    /// The radius of the full level of detail, in Voxels, where there are rings.
    pub d0: Option<f64>,
}

/// A Reference's key: names and readable values. The same names and values are the same picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    slug: String,
    inputs: BTreeMap<String, String>,
}

impl Key {
    pub fn new(
        facts: &Facts,
        camera: &Camera,
        samples: u32,
        renderer: Vec<(&'static str, String)>,
    ) -> Self {
        let mut inputs: BTreeMap<String, String> = renderer
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect();
        let mine = [
            ("item", facts.item.clone()),
            ("ground", facts.ground.clone()),
            ("time", facts.time.map_or("none".into(), |v| v.to_string())),
            ("date", facts.date.to_string()),
            (
                "generator",
                facts.generator.map_or("none".into(), |v| v.to_string()),
            ),
            ("voxels", format!("{:016x}", facts.voxels)),
            ("water", format!("{:016x}", facts.water)),
            ("d0", facts.d0.map_or("none".into(), |v| v.to_string())),
            ("camera", format!("{camera:?}")),
            ("samples", samples.to_string()),
        ];
        inputs.extend(mine.map(|(name, value)| (name.to_string(), value)));
        let slug = facts
            .item
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        Self { slug, inputs }
    }

    /// The entry's file name, without its ending: the item, then the hash of the key.
    pub fn name(&self) -> String {
        let mut text = String::new();
        for (name, value) in &self.inputs {
            text += &format!("{name}={value}\n");
        }
        format!("{}-{:016x}", self.slug, fnv1a(text.as_bytes()))
    }
}

/// `<name>.json`.
#[derive(Debug, Deserialize, Serialize)]
struct Header {
    format: u32,
    key: BTreeMap<String, String>,
    width: u32,
    height: u32,
    pre_exposure: u32,
    /// How long the samples took to draw.
    seconds: f64,
    bytes: u64,
    checksum: String,
}

/// A folder of kept References.
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The mean kept for `key`, if a whole one is there. A damaged or short entry is reported, and
    /// is not given.
    pub fn load(&self, key: &Key) -> Option<ReferenceMean> {
        match self.read(key) {
            Ok(mean) => mean,
            Err(why) => {
                eprintln!(
                    "    Reference: the entry {} is damaged ({why}); it is drawn again",
                    key.name()
                );
                None
            }
        }
    }

    fn read(&self, key: &Key) -> Result<Option<ReferenceMean>, Box<dyn Error>> {
        let name = key.name();
        let text = match std::fs::read_to_string(self.dir.join(format!("{name}.json"))) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let header: Header = serde_json::from_str(&text)?;
        if header.format != FORMAT || header.key != key.inputs {
            return Err("its key is not the one it is filed under".into());
        }
        let texels = std::fs::read(self.dir.join(format!("{name}.ref")))?;
        let whole =
            u64::from(header.width) * u64::from(header.height) * u64::from(MEAN_TEXEL_BYTES);
        if texels.len() as u64 != header.bytes || header.bytes != whole {
            return Err(format!("{} bytes of {whole}", texels.len()).into());
        }
        if format!("{:016x}", fnv1a(&texels)) != header.checksum {
            return Err("its checksum is wrong".into());
        }
        Ok(Some(ReferenceMean {
            width: header.width,
            height: header.height,
            pre_exposure: header.pre_exposure,
            texels,
        }))
    }

    /// Keeps `mean` under `key`, over a damaged entry of that name.
    pub fn save(
        &self,
        key: &Key,
        mean: &ReferenceMean,
        seconds: f64,
    ) -> Result<(), Box<dyn Error>> {
        std::fs::create_dir_all(&self.dir)?;
        let name = key.name();
        let header = Header {
            format: FORMAT,
            key: key.inputs.clone(),
            width: mean.width,
            height: mean.height,
            pre_exposure: mean.pre_exposure,
            seconds,
            bytes: mean.texels.len() as u64,
            checksum: format!("{:016x}", fnv1a(&mean.texels)),
        };
        write_whole(&self.dir.join(format!("{name}.ref")), &mean.texels)?;
        let text = serde_json::to_string_pretty(&header)?;
        write_whole(&self.dir.join(format!("{name}.json")), text.as_bytes())?;
        Ok(())
    }
}

/// Writes `bytes` to `path` so that `path` is never half of them.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut part = path.as_os_str().to_owned();
    part.push(format!(".tmp-{}", std::process::id()));
    let mut file = std::fs::File::create(&part)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&part, path)
}

/// What a run does with References.
pub struct References {
    store: Store,
    /// With `--references-only N`, how many more may be drawn; `None` draws all that are missing.
    left: Option<u32>,
    pub drawn: u32,
    pub missing: u32,
}

impl References {
    pub fn new(dir: PathBuf, most: Option<u32>) -> Self {
        Self {
            store: Store::new(dir),
            left: most,
            drawn: 0,
            missing: 0,
        }
    }

    /// The mean of the Reference of `samples` samples of `camera` on `gpu`: from the store, or drawn
    /// now and kept. `None` if it is missing and this run draws no more.
    pub fn mean(
        &mut self,
        gpu: &mut Offscreen,
        facts: &Facts,
        camera: &Camera,
        samples: u32,
    ) -> Result<Option<ReferenceMean>, Box<dyn Error>> {
        // A big light tree that is still being built would make the first samples another picture.
        gpu.wait_for_emitters();
        let key = Key::new(facts, camera, samples, gpu.reference_inputs(camera));
        if let Some(mean) = self.store.load(&key) {
            eprintln!("    Reference: from the store ({})", key.name());
            return Ok(Some(mean));
        }
        if self.left == Some(0) {
            self.missing += 1;
            eprintln!("    Reference: missing ({})", key.name());
            return Ok(None);
        }
        let began = Instant::now();
        for _ in 0..samples {
            gpu.reference_sample(camera);
        }
        let mean = gpu.read_reference_mean();
        let seconds = began.elapsed().as_secs_f64();
        self.store.save(&key, &mean, seconds)?;
        eprintln!("    Reference: drawn, {seconds:.0} s ({})", key.name());
        self.left = self.left.map(|n| n - 1);
        self.drawn += 1;
        Ok(Some(mean))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            item: "clip dig-a-wall frame 30".into(),
            ground: "scene WindowRoom".into(),
            time: Some(0.5),
            date: 172,
            generator: None,
            voxels: 1,
            water: 2,
            d0: None,
        }
    }

    fn camera() -> Camera {
        super::super::super::tour::camera_of([0.0, 100.0, 0.0], [10.0, 100.0, 0.0])
    }

    fn renderer() -> Vec<(&'static str, String)> {
        vec![("code", "abc".into()), ("view", "def".into())]
    }

    fn key() -> Key {
        Key::new(&facts(), &camera(), 16, renderer())
    }

    #[test]
    fn the_same_inputs_give_the_same_key_and_each_changed_one_another() {
        assert_eq!(key(), key());
        assert_eq!(key().name(), key().name());
        assert!(key().name().starts_with("clip-dig-a-wall-frame-30-"));

        let mut others = Vec::new();
        let changes: [fn(&mut Facts); 8] = [
            |f| f.item = "clip dig-a-wall frame 31".into(),
            |f| f.ground = "scene RedWall".into(),
            |f| f.time = Some(0.6),
            |f| f.date = 1,
            |f| f.generator = Some(45),
            |f| f.voxels = 3,
            |f| f.water = 3,
            |f| f.d0 = Some(100.0),
        ];
        for change in changes {
            let mut changed = facts();
            change(&mut changed);
            others.push(Key::new(&changed, &camera(), 16, renderer()));
        }
        let mut moved = camera();
        moved.yaw += 1e-9;
        others.push(Key::new(&facts(), &moved, 16, renderer()));
        let mut wider = camera();
        wider.fov_y += 0.1;
        others.push(Key::new(&facts(), &wider, 16, renderer()));
        others.push(Key::new(&facts(), &camera(), 17, renderer()));
        for i in 0..renderer().len() {
            let mut changed = renderer();
            changed[i].1 += "x";
            others.push(Key::new(&facts(), &camera(), 16, changed));
        }

        let mut names: Vec<String> = others.iter().map(Key::name).collect();
        names.push(key().name());
        let all = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all);
    }

    #[test]
    fn a_kept_mean_comes_back_and_a_damaged_one_does_not() {
        let dir = std::env::temp_dir().join(format!("bvx-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.clone());
        let mean = ReferenceMean {
            width: 4,
            height: 2,
            pre_exposure: 3,
            texels: (0..64).collect(),
        };
        assert_eq!(store.load(&key()), None);
        store.save(&key(), &mean, 1.0).unwrap();
        assert_eq!(store.load(&key()), Some(mean.clone()));

        // Short, then of the right length with a byte wrong, then with half a JSON.
        let data = dir.join(format!("{}.ref", key().name()));
        std::fs::write(&data, &mean.texels[..63]).unwrap();
        assert_eq!(store.load(&key()), None);
        let mut wrong = mean.texels.clone();
        wrong[5] ^= 1;
        std::fs::write(&data, &wrong).unwrap();
        assert_eq!(store.load(&key()), None);
        store.save(&key(), &mean, 1.0).unwrap();
        assert_eq!(store.load(&key()), Some(mean.clone()));
        let header = dir.join(format!("{}.json", key().name()));
        let text = std::fs::read_to_string(&header).unwrap();
        std::fs::write(&header, &text[..text.len() / 2]).unwrap();
        assert_eq!(store.load(&key()), None);

        // A stopped run leaves only its temporary file, which is not an entry.
        std::fs::remove_file(&header).unwrap();
        assert_eq!(store.load(&key()), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
