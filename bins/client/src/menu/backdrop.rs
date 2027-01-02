//! What is behind Home: the saved pictures of the last World played, which drift and fade into
//! one another (#832, `docs/menus.md`, "Saved pictures"). With Reduce motion they stay still, and
//! still fade. Without a saved picture it is the shipped picture of a Planet from orbit, and
//! without that file a plain background.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use egui::{
    Color32, ColorImage, Context, Rect, TextureHandle, TextureId, TextureOptions, Ui, vec2,
};

use super::home::cover;
use super::{motion, theme};

/// The shipped picture, beside the game or in the source tree.
const SHIPPED: &str = "assets/planet.png";

/// The pictures on the GPU, or on their way there. Dropped as a whole when a World is opened.
#[derive(Default)]
pub struct Backdrop {
    coming: Option<Receiver<Vec<ColorImage>>>,
    /// Newest first.
    pictures: Vec<TextureHandle>,
    /// When the first was shown, on egui's clock.
    since: Option<f64>,
}

impl Backdrop {
    /// Reads `saved` (newest first) on a thread of its own, or the shipped picture if none of them
    /// can be read. No picture is wider or higher than `most` pixels.
    pub fn load(saved: Vec<PathBuf>, most: usize) -> Self {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new().name("home-pictures".into());
        let started = thread.spawn(move || {
            let mut images: Vec<ColorImage> =
                saved.iter().filter_map(|path| read(path, most)).collect();
            if images.is_empty() {
                images.extend(shipped().and_then(|path| read(&path, most)));
            }
            // Home may be gone; that is fine.
            let _ = sender.send(images);
        });
        if let Err(error) = started {
            eprintln!("warning: no picture for the Home screen: {error}");
        }
        Self {
            coming: Some(receiver),
            ..Self::default()
        }
    }

    /// The newest picture and its width over its height, for the Continue line.
    pub fn newest(&self) -> Option<(TextureId, f32)> {
        self.pictures
            .first()
            .map(|texture| (texture.id(), aspect(texture)))
    }

    /// Draws the backdrop over the whole of `ui`.
    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        let window = ui.max_rect();
        ui.painter().rect_filled(window, 0.0, theme::INK);
        if self.pictures.is_empty() {
            return;
        }
        ctx.request_repaint();
        let (now, pointer) = ctx.input(|i| (i.time, i.pointer.latest_pos()));
        let time = now - *self.since.get_or_insert(now);
        let still = motion::reduce_motion(&ctx);
        let (under, over, shown) = turn(time, self.pictures.len());
        // The pointer moves the picture a little.
        let lean = pointer.filter(|_| !still).map_or(vec2(0.0, 0.0), |at| {
            (at - window.center()) / window.size().max_elem().max(1.0)
        });
        let paint = |place: usize, turns: u64, alpha: f32| {
            let picture = &self.pictures[place];
            let mut uv = cover(aspect(picture), window.aspect_ratio());
            if !still {
                // Each turn drifts its own way, from the same size so that a fade does not jump.
                let age = (time - turns as f64 * f64::from(motion::PICTURE_STAYS)) as f32;
                let along = age / (motion::PICTURE_STAYS + motion::PICTURE_FADE);
                let sign = if turns.is_multiple_of(2) { 1.0 } else { -1.0 };
                let size = uv.size() * (0.94 - 0.03 * along);
                let drift = vec2(sign * 0.012 * along, 0.006 * along) + lean * 0.012;
                uv = Rect::from_center_size(uv.center() + drift, size);
            }
            egui::Image::new((picture.id(), window.size()))
                .uv(uv)
                .tint(Color32::WHITE.gamma_multiply(alpha))
                .paint_at(ui, window);
        };
        let turns = (time / f64::from(motion::PICTURE_STAYS)) as u64;
        if let Some(under) = under {
            paint(under, turns.saturating_sub(1), 1.0);
        }
        paint(over, turns, shown);
    }

    fn receive(&mut self, ctx: &Context) {
        let Some(coming) = &self.coming else { return };
        match coming.try_recv() {
            Ok(images) => {
                self.pictures = images
                    .into_iter()
                    .enumerate()
                    .map(|(place, image)| {
                        let name = format!("home-picture-{place}");
                        ctx.load_texture(name, image, TextureOptions::LINEAR)
                    })
                    .collect();
                self.coming = None;
            }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint(),
            Err(mpsc::TryRecvError::Disconnected) => self.coming = None,
        }
    }
}

fn aspect(texture: &TextureHandle) -> f32 {
    let [width, height] = texture.size();
    width as f32 / height.max(1) as f32
}

/// Which pictures of `count` are up `time` seconds in: the one still under, if a fade is going on,
/// the one over it, and how far that one has faded in.
fn turn(time: f64, count: usize) -> (Option<usize>, usize, f32) {
    let stays = f64::from(motion::PICTURE_STAYS);
    let turns = (time / stays) as usize;
    let into = (time - turns as f64 * stays) as f32;
    let over = turns % count.max(1);
    if count < 2 || turns == 0 || into >= motion::PICTURE_FADE {
        return (None, over, 1.0);
    }
    let under = (turns - 1) % count;
    (Some(under), over, into / motion::PICTURE_FADE)
}

/// The shipped picture's path, if the file is there.
fn shipped() -> Option<PathBuf> {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|folder| folder.join(SHIPPED)));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(SHIPPED);
    beside
        .into_iter()
        .chain([source])
        .find(|path| path.is_file())
}

/// A PNG of eight bits a channel, RGB or RGBA, made small enough for `most` pixels a side. A file
/// that cannot be read is a warning and no picture.
fn read(path: &Path, most: usize) -> Option<ColorImage> {
    let picture = (|| -> Result<ColorImage, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let decoder = png::Decoder::new(std::io::BufReader::new(file));
        let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
        let size = reader.output_buffer_size().ok_or("it is too large")?;
        let mut pixels = vec![0; size];
        let info = reader.next_frame(&mut pixels).map_err(|e| e.to_string())?;
        let channels = match (info.color_type, info.bit_depth) {
            (png::ColorType::Rgb, png::BitDepth::Eight) => 3,
            (png::ColorType::Rgba, png::BitDepth::Eight) => 4,
            other => return Err(format!("{other:?} is not a kind the game reads")),
        };
        pixels.truncate(info.buffer_size());
        let (width, height) = (info.width as usize, info.height as usize);
        Ok(shrunk(&pixels, channels, width, height, most))
    })();
    match picture {
        Ok(picture) => Some(picture),
        Err(error) => {
            eprintln!("warning: cannot read {}: {error}", path.display());
            None
        }
    }
}

/// `pixels` with every `n`th pixel across and down, for the least `n` that fits in `most`.
fn shrunk(pixels: &[u8], channels: usize, width: usize, height: usize, most: usize) -> ColorImage {
    let step = width.max(height).div_ceil(most.max(1)).max(1);
    let size = [width.div_ceil(step), height.div_ceil(step)];
    let out = (0..height)
        .step_by(step)
        .flat_map(|y| {
            (0..width)
                .step_by(step)
                .map(move |x| (y * width + x) * channels)
        })
        .map(|at| Color32::from_rgb(pixels[at], pixels[at + 1], pixels[at + 2]))
        .collect();
    ColorImage::new(size, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pictures_take_turns_and_the_one_before_stays_under_a_fade() {
        assert_eq!(turn(1.0, 3), (None, 0, 1.0));
        let stays = f64::from(motion::PICTURE_STAYS);
        let (under, over, shown) = turn(stays + f64::from(motion::PICTURE_FADE) / 2.0, 3);
        assert_eq!((under, over), (Some(0), 1));
        assert!((shown - 0.5).abs() < 1e-3);
        assert_eq!(turn(3.0 * stays + 5.0, 3), (None, 0, 1.0));
        assert_eq!(turn(stays + 0.1, 1), (None, 0, 1.0), "one picture stays");
    }

    #[test]
    fn a_picture_too_large_for_the_gpu_is_made_smaller() {
        let pixels = vec![9; 10 * 4 * 3];
        assert_eq!(shrunk(&pixels, 3, 10, 4, 4).size, [4, 2]);
        assert_eq!(shrunk(&pixels, 3, 10, 4, 100).size, [10, 4]);
    }
}
