//! What a run of the test set writes: `run.json`, each `scores.json`, the PNGs and the videos.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use render::Image;
use serde::{Deserialize, Serialize};

use crate::bench::write_png;

/// `RUN/run.json`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Record {
    pub format: u32,
    pub label: String,
    pub commit: String,
    pub adapter: String,
    pub size: [u32; 2],
    pub stills: Vec<String>,
    pub clips: Vec<String>,
}

/// A run being written. `run.json` lists what is complete, and is written again after each still
/// and clip, so that a run drawn in several parts, or stopped, holds what it has.
pub struct Run {
    pub dir: PathBuf,
    pub record: Record,
}

impl Run {
    /// Opens `dir`: a run that is there of the same commit and size is added to.
    pub fn open(dir: &Path, label: Option<&str>, size: (u32, u32)) -> Result<Self, Box<dyn Error>> {
        Self::open_at(dir, label, size, commit())
    }

    fn open_at(
        dir: &Path,
        label: Option<&str>,
        size: (u32, u32),
        commit: String,
    ) -> Result<Self, Box<dyn Error>> {
        let mut record = Record {
            format: 1,
            label: label.map_or_else(|| commit.clone(), str::to_string),
            commit,
            adapter: String::new(),
            size: [size.0, size.1],
            stills: Vec::new(),
            clips: Vec::new(),
        };
        if let Ok(text) = std::fs::read_to_string(dir.join("run.json")) {
            let old: Record = serde_json::from_str(&text)?;
            if old.commit != record.commit || old.size != record.size {
                return Err(format!(
                    "{} holds a run of {} at {}x{}: give another --out",
                    dir.display(),
                    old.commit,
                    old.size[0],
                    old.size[1]
                )
                .into());
            }
            record.adapter = old.adapter;
            record.stills = old.stills;
            record.clips = old.clips;
        }
        Ok(Self {
            dir: dir.to_path_buf(),
            record,
        })
    }

    pub fn adapter(&mut self, name: &str) {
        self.record.adapter = name.to_string();
    }

    pub fn still(&mut self, name: &str) -> Result<(), Box<dyn Error>> {
        add(&mut self.record.stills, name);
        self.write()
    }

    pub fn clip(&mut self, name: &str) -> Result<(), Box<dyn Error>> {
        add(&mut self.record.clips, name);
        self.write()
    }

    fn write(&self) -> Result<(), Box<dyn Error>> {
        let text = serde_json::to_string_pretty(&self.record)?;
        std::fs::write(self.dir.join("run.json"), text)?;
        Ok(())
    }
}

fn add(list: &mut Vec<String>, name: &str) {
    if !list.iter().any(|n| n == name) {
        list.push(name.to_string());
    }
}

/// The commit of the working tree, with `-dirty` where it has changes that are not in it.
fn commit() -> String {
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    match git(&["rev-parse", "--short=12", "HEAD"]) {
        Some(head) => match git(&["status", "--porcelain", "--untracked-files=no"]) {
            Some(changes) if !changes.is_empty() => format!("{head}-dirty"),
            _ => head,
        },
        None => "unknown".into(),
    }
}

/// A still's or a clip's `scores.json`. For all scores lower is better.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sheet {
    pub name: String,
    pub title: String,
    pub scores: BTreeMap<String, Option<f64>>,
    pub times_ms: BTreeMap<String, f64>,
}

impl Sheet {
    pub fn write(&self, dir: &Path) -> Result<(), Box<dyn Error>> {
        std::fs::write(dir.join("scores.json"), serde_json::to_string_pretty(self)?)?;
        Ok(())
    }
}

/// How many PNG writers a run has, which is also how many images may wait for one: every thread
/// but the frame's, as far as a sixteenth of the free memory holds their images.
fn writers(threads: usize, free_memory: u64, image_bytes: usize) -> usize {
    let fit = free_memory / 16 / image_bytes.max(1) as u64;
    usize::try_from(fit)
        .unwrap_or(usize::MAX)
        .clamp(1, threads.max(1))
}

/// PNG files written on the machine's threads, in bounded memory: [`Writer::push`] waits while
/// every writer has work.
pub struct Writer {
    send: Option<SyncSender<(PathBuf, Image)>>,
    threads: Vec<JoinHandle<()>>,
    failed: Arc<Mutex<Option<String>>>,
}

impl Writer {
    pub fn new(image_bytes: usize) -> Self {
        let n = writers(
            machine::bulk_threads(),
            machine::profile().memory,
            image_bytes,
        );
        let (send, receive) = sync_channel::<(PathBuf, Image)>(n);
        let receive = Arc::new(Mutex::new(receive));
        let failed = Arc::new(Mutex::new(None));
        let threads = (0..n)
            .map(|_| {
                let (receive, failed) = (receive.clone(), failed.clone());
                std::thread::spawn(move || {
                    loop {
                        // The lock is held to take one image, not to write it.
                        let next = receive.lock().expect("a writer panicked").recv();
                        let Ok((path, image)) = next else {
                            return;
                        };
                        // A failure is kept and the queue is still drained, so no push waits on it.
                        if let Err(e) = write_png(&path, &image) {
                            failed
                                .lock()
                                .expect("a writer panicked")
                                .get_or_insert_with(|| format!("{}: {e}", path.display()));
                        }
                    }
                })
            })
            .collect();
        Self {
            send: Some(send),
            threads,
            failed,
        }
    }

    pub fn push(&self, path: PathBuf, image: Image) -> Result<(), Box<dyn Error>> {
        let send = self.send.as_ref().ok_or("the writer is finished")?;
        send.send((path, image))
            .map_err(|_| "the PNG writers are gone")?;
        Ok(())
    }

    /// Waits for every image pushed to be on disk.
    pub fn finish(mut self) -> Result<(), Box<dyn Error>> {
        drop(self.send.take());
        for thread in self.threads.drain(..) {
            thread.join().map_err(|_| "a PNG writer panicked")?;
        }
        match self.failed.lock().map_err(|_| "a writer panicked")?.take() {
            Some(e) => Err(e.into()),
            None => Ok(()),
        }
    }
}

/// Makes `dir/clip.mp4` of `dir/frames` at `fps`, with the ffmpeg that is on PATH. With none the
/// frames are all there is, which it says.
pub fn video(dir: &Path, fps: u32) -> Result<(), Box<dyn Error>> {
    if Command::new("ffmpeg").arg("-version").output().is_err() {
        eprintln!(
            "    no ffmpeg on PATH: no clip.mp4, the frames are in {}",
            dir.join("frames").display()
        );
        return Ok(());
    }
    let status = Command::new("ffmpeg")
        .args(["-y", "-hide_banner", "-loglevel", "error", "-framerate"])
        .arg(fps.to_string())
        .arg("-i")
        .arg(dir.join("frames").join("%06d.png"))
        // The crop keeps an odd size, of a quick check, within what yuv420p can hold.
        .args(["-vf", "crop=trunc(iw/2)*2:trunc(ih/2)*2"])
        .args(["-c:v", "libx264", "-preset", "slow", "-crf", "14"])
        .args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"])
        .arg(dir.join("clip.mp4"))
        .status()?;
    if !status.success() {
        return Err(format!("ffmpeg ended with {status}").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bvx-828-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn run_json_keeps_the_layouts_fields_and_adds_the_parts_of_a_run() {
        let dir = dir("record");
        let mut run = Run::open_at(&dir, None, (64, 36), "abc".into()).unwrap();
        run.adapter("a GPU");
        run.still("room-noon").unwrap();
        let mut again = Run::open_at(&dir, Some("ignored"), (64, 36), "abc".into()).unwrap();
        again.clip("forest-walk").unwrap();
        again.still("room-noon").unwrap();
        let text = std::fs::read_to_string(dir.join("run.json")).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["format"], 1);
        assert_eq!(value["commit"], "abc");
        assert_eq!(value["adapter"], "a GPU");
        assert_eq!(value["size"], serde_json::json!([64, 36]));
        assert_eq!(value["stills"], serde_json::json!(["room-noon"]));
        assert_eq!(value["clips"], serde_json::json!(["forest-walk"]));
        // Another build's run is not mixed in.
        assert!(Run::open_at(&dir, None, (64, 36), "def".into()).is_err());
        assert!(Run::open_at(&dir, None, (32, 18), "abc".into()).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_score_that_there_is_not_is_null() {
        let sheet = Sheet {
            name: "a".into(),
            title: "A".into(),
            scores: BTreeMap::from([("settle_ms".to_string(), None)]),
            times_ms: BTreeMap::new(),
        };
        let value = serde_json::to_value(&sheet).unwrap();
        assert!(value["scores"]["settle_ms"].is_null());
        assert_eq!(value["name"], "a");
        assert_eq!(value["title"], "A");
    }

    #[test]
    fn the_writers_fit_the_machine_with_a_floor_and_a_ceiling() {
        const FRAME: usize = 2560 * 1440 * 4;
        assert_eq!(writers(3, 5 << 30, FRAME), 3);
        assert_eq!(writers(31, 50 << 30, FRAME), 31);
        assert_eq!(writers(31, 1 << 20, FRAME), 1);
    }

    #[test]
    fn the_writers_write_every_image() {
        let dir = dir("writer");
        let writer = Writer::new(16);
        for n in 0..40u8 {
            let image = Image {
                width: 2,
                height: 2,
                rgba: vec![n; 16],
            };
            writer.push(dir.join(format!("{n}.png")), image).unwrap();
        }
        writer.finish().unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 40);
        let _ = std::fs::remove_dir_all(dir);
    }
}
