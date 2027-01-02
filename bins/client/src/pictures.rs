//! Leaving a Save keeps a picture of the player's view (#831, `docs/menus.md` "Saved pictures").
//!
//! [`leave`] is the one way out of a Save. Closing the window takes it (`App::leave_save`), and so
//! does a change of Planet; "Save and quit" (#832) is to take it too. The frame thread only records
//! a copy of the view ([`render::Capture`]); a thread of its own reads it back, encodes it and,
//! once the Save is closed, writes it.

use std::path::PathBuf;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// The longest a picture waits for the GPU before it is given up.
const READBACK: Duration = Duration::from_secs(5);

/// The view of a Save that is being left, and where its pictures are kept.
pub(crate) struct Picture {
    pub view: render::Capture,
    /// [`save::Save::pictures_dir`].
    pub folder: PathBuf,
    /// What recording `view` cost the frame thread.
    pub frame_thread: Duration,
}

/// A picture that is being written. A process must [`Writing::finish`] it before it ends.
pub(crate) struct Writing(JoinHandle<()>);

impl Writing {
    /// For tests: a picture that is being written until `thread` ends.
    #[cfg(test)]
    pub fn held(thread: JoinHandle<()>) -> Self {
        Self(thread)
    }

    /// Whether the picture is on disk, or has been given up.
    pub fn is_finished(&self) -> bool {
        self.0.is_finished()
    }

    /// Waits until the picture is on disk, or has been given up.
    pub fn finish(self) {
        if self.0.join().is_err() {
            eprintln!("warning: no picture of the Save was kept: its thread panicked");
        }
    }
}

/// Leaves a Save: `close` puts the Save on disk, here and now, and `picture` becomes its newest
/// saved picture, on a thread of its own. The picture is encoded meanwhile, but **nothing of it
/// is written before the Save is closed**, so a nearly full disk gives its room to the Save.
///
/// A picture that cannot be read or written is a warning: the Save and its older pictures stay as
/// they were. `earlier` is a picture still being written, which is written first. Gives the
/// picture that is then on its way, if any.
pub(crate) fn leave(
    picture: Option<Picture>,
    earlier: Option<Writing>,
    close: impl FnOnce(),
) -> Option<Writing> {
    let Some(picture) = picture else {
        close();
        return earlier;
    };
    // Dropped when the Save is closed.
    let (open, closed) = mpsc::channel::<()>();
    let thread = thread::Builder::new()
        .name("save-picture".into())
        .spawn(move || {
            let Picture {
                view,
                folder,
                frame_thread,
            } = picture;
            let began = Instant::now();
            let image = view.read(READBACK);
            let read = began.elapsed();
            let began = Instant::now();
            let png = image.and_then(|image| {
                let bytes = encode(&image).map_err(|e| format!("cannot encode it: {e}"))?;
                Ok((image.width, image.height, bytes))
            });
            let encoded = began.elapsed();
            // Nothing is ever sent: this returns when the sender is dropped.
            let _ = closed.recv();
            if let Some(earlier) = earlier {
                earlier.finish();
            }
            let began = Instant::now();
            let kept = png.and_then(|(width, height, bytes)| {
                let path = save::keep_picture(&folder, &bytes)
                    .map_err(|e| format!("cannot write it to {}: {e}", folder.display()))?;
                Ok((width, height, bytes.len(), path))
            });
            let ms = |time: Duration| time.as_secs_f64() * 1e3;
            match kept {
                Ok((width, height, bytes, path)) => eprintln!(
                    "Save picture: {width} x {height}, {bytes} bytes, {}; frame thread {:.2} ms; \
                     read back {:.1} ms, encode {:.1} ms, write {:.1} ms",
                    path.display(),
                    ms(frame_thread),
                    ms(read),
                    ms(encoded),
                    ms(began.elapsed()),
                ),
                Err(error) => eprintln!("warning: no picture of the Save was kept: {error}"),
            }
        });
    close();
    drop(open);
    match thread {
        Ok(thread) => Some(Writing(thread)),
        Err(error) => {
            eprintln!("warning: no picture of the Save was kept: {error}");
            None
        }
    }
}

/// `image` as a PNG file. The view is opaque, so it is kept without an alpha channel.
fn encode(image: &render::Image) -> Result<Vec<u8>, png::EncodingError> {
    let (pixels, _) = image.rgba.as_chunks::<4>();
    let rgb: Vec<u8> = pixels.iter().flat_map(|&[r, g, b, _]| [r, g, b]).collect();
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, image.width, image.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&rgb)?;
    writer.finish()?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use render::{Camera, Offscreen, PICTURE_MAX, Scene};

    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("bhayanak-leave-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open_save(data: &Path) -> save::Save {
        let meta = save::Meta::new("a", "A", 7, "settings");
        save::create(&save::save_dir(data, "a"), &meta, &[]).unwrap()
    }

    /// A view that has been drawn, as the window's is when it is closed.
    fn view() -> Offscreen {
        let mut offscreen = Offscreen::new(64, 36, &Scene::default()).unwrap();
        let camera = Camera::looking_at([0.0, 0.0, 2_000_100.0], [0.0, 5.0, 2_000_000.0]);
        offscreen.draw_frame(&camera, false, Duration::ZERO);
        offscreen
    }

    fn picture(offscreen: &mut Offscreen, folder: PathBuf) -> Picture {
        Picture {
            view: offscreen.capture(PICTURE_MAX),
            folder,
            frame_thread: Duration::ZERO,
        }
    }

    /// The RGB of a kept picture.
    fn decode(path: &Path) -> (u32, u32, Vec<u8>) {
        let decoder = png::Decoder::new(std::io::BufReader::new(fs::File::open(path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut rgb).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgb);
        (info.width, info.height, rgb)
    }

    /// The path that closing the window takes: the Save is closed, and then the view is the
    /// Save's newest picture.
    #[test]
    fn leaving_a_save_keeps_the_view_once_the_save_is_closed() {
        let data = test_dir("keeps");
        let mut save = open_save(&data);
        let folder = save.pictures_dir().unwrap();
        let mut offscreen = view();
        let shown = offscreen.shown();

        let first = picture(&mut offscreen, folder.clone());
        let writing = leave(Some(first), None, || {
            // Long enough for the thread to have encoded it.
            thread::sleep(Duration::from_millis(200));
            assert!(save::pictures_of(&data, "a").is_empty(), "not before");
            save.finish().unwrap();
        })
        .expect("a picture is on its way");
        writing.finish();

        let kept = save::pictures_of(&data, "a");
        assert_eq!(kept.len(), 1);
        let (width, height, rgb) = decode(&kept[0]);
        assert_eq!((width, height), (shown.width, shown.height));
        let (pixels, _) = shown.rgba.as_chunks::<4>();
        let expected: Vec<u8> = pixels.iter().flat_map(|&[r, g, b, _]| [r, g, b]).collect();
        assert_eq!(rgb, expected);

        // Three more, each written after the one before it: the first is gone.
        let first = fs::read(&kept[0]).unwrap();
        let mut writing = None;
        for _ in 0..3 {
            let next = picture(&mut offscreen, folder.clone());
            writing = leave(Some(next), writing, || {});
        }
        writing.expect("a picture is on its way").finish();
        let kept = save::pictures_of(&data, "a");
        assert_eq!(kept.len(), save::PICTURES_KEPT);
        let names: Vec<_> = kept.iter().map(|p| p.file_name().unwrap()).collect();
        assert_eq!(names, ["00000004.png", "00000003.png", "00000002.png"]);
        assert_eq!(fs::read(&kept[2]).unwrap(), first, "the same view");
        let _ = fs::remove_dir_all(data);
    }

    #[test]
    fn a_picture_that_cannot_be_written_still_closes_the_save() {
        let data = test_dir("cannot");
        let mut save = open_save(&data);
        // A file where the pictures' folder would be: nothing can be written into it.
        let folder = data.join("in the way");
        fs::write(&folder, b"a file").unwrap();
        let mut closed = false;
        let picture = picture(&mut view(), folder.clone());
        leave(Some(picture), None, || {
            save.finish().unwrap();
            closed = true;
        })
        .expect("a picture is on its way")
        .finish();
        assert!(closed);
        assert_eq!(fs::read(&folder).unwrap(), b"a file");
        assert!(save::open(&save::save_dir(&data, "a")).is_ok());
        let _ = fs::remove_dir_all(data);
    }

    /// A run with no Save (a flythrough, or the loading screen) has no picture to keep, and
    /// leaving is only the closing.
    #[test]
    fn leaving_with_no_picture_only_closes() {
        let mut closed = false;
        assert!(leave(None, None, || closed = true).is_none());
        assert!(closed);
    }
}
