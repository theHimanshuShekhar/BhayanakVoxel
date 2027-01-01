//! The picture of the player's view without anything painted over it, for the saved pictures of a
//! Save (#831, `docs/menus.md` "Saved pictures").
//!
//! The menu, the hotbar, the Ghost and the debug panels are painted by egui onto the window's
//! surface, after the copy pass, and never into the images that the tracer made. So the picture is
//! that copy pass run again, into a texture of its own: nothing is traced again, and nothing of the
//! overlay can be in it.
//!
//! The frame thread only records the copy and submits it ([`Capture`]). Waiting for the GPU and
//! reading the pixels back is [`Capture::read`], for another thread.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::composite::Composite;
use crate::offscreen::Image;
use crate::tracer::{IMAGE_FORMAT, Plane};

/// The largest saved picture.
pub const PICTURE_MAX: (u32, u32) = (1920, 1080);

/// `size` made to fit inside `max` with its shape kept, and never made larger.
pub fn fit_within((width, height): (u32, u32), max: (u32, u32)) -> (u32, u32) {
    if width <= max.0 && height <= max.1 {
        return (width, height);
    }
    let scale = (f64::from(max.0) / f64::from(width)).min(f64::from(max.1) / f64::from(height));
    let fit = |side: u32, most: u32| ((f64::from(side) * scale).round() as u32).clamp(1, most);
    (fit(width, max.0), fit(height, max.1))
}

/// The sizes the copy passes draw at, the last one the picture's. A pass that samples bilinearly
/// skips texels if it shrinks to less than half, so a larger image is halved first.
fn steps(source: (u32, u32), picture: (u32, u32)) -> Vec<(u32, u32)> {
    let mut sizes = Vec::new();
    let mut size = source;
    while size.0 > 2 * picture.0 || size.1 > 2 * picture.1 {
        size = (size.0.div_ceil(2), size.1.div_ceil(2));
        sizes.push(size);
    }
    sizes.push(picture);
    sizes
}

/// The copy pass of the pictures, made with the device so that leaving a Save builds no pipeline.
pub(crate) struct Capturer {
    composite: Composite,
}

impl Capturer {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        Self {
            composite: Composite::new(device, IMAGE_FORMAT),
        }
    }

    /// Records and submits the copy of what the window shows, `primary` and `reference` mixed by
    /// `fade`, both of `size`, made to fit `max`. It waits for nothing.
    pub(crate) fn capture(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        (primary, reference): (&Plane, &Plane),
        fade: f32,
        size: (u32, u32),
        max: (u32, u32),
    ) -> Capture {
        let picture = fit_within(size, max);
        self.composite.set_fade(queue, fade);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut group = self.composite.group(device, primary, reference);
        let mut drawn = None;
        for step in steps(size, picture) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("picture"),
                size: extent(step),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: IMAGE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            {
                let to = [Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })];
                let into = wgpu::RenderPassDescriptor {
                    label: Some("picture"),
                    color_attachments: &to,
                    ..Default::default()
                };
                // A picture is not part of a frame, and has its own submit: nothing to time.
                let mut pass = encoder.begin_render_pass(&into); // untimed
                self.composite.draw(&mut pass, &group);
            }
            // The next step reads this one: both of the pass's images are it, so the fade mixes
            // it with itself.
            group = self.composite.group_of_views(device, &view, &view);
            drawn = Some(texture);
        }
        let texture = drawn.expect("there is always a last step");
        // Rows in a texture-to-buffer copy start at multiples of 256 bytes.
        let row = (picture.0 * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("picture readback"),
            size: u64::from(row) * u64::from(picture.1),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(picture.1),
                },
            },
            extent(picture),
        );
        queue.submit([encoder.finish()]);
        let (sender, mapped) = mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                // The reader may have given up waiting.
                let _ = sender.send(result);
            });
        Capture {
            device: device.clone(),
            buffer,
            size: picture,
            row,
            mapped,
        }
    }
}

fn extent((width, height): (u32, u32)) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

/// A picture on its way from the GPU. It holds its own handle on the device, so it can be read on
/// any thread and after the renderer has gone on drawing.
pub struct Capture {
    device: wgpu::Device,
    buffer: wgpu::Buffer,
    size: (u32, u32),
    row: u32,
    mapped: Receiver<std::result::Result<(), wgpu::BufferAsyncError>>,
}

impl Capture {
    /// The picture's width and height.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Waits for the GPU, at most `longest`, and gives the picture. It blocks, so it is not for the
    /// frame thread. It only ever polls the device without waiting: a poll that waits holds the
    /// lock that the frame thread's next submit needs.
    pub fn read(self, longest: Duration) -> std::result::Result<Image, String> {
        let began = Instant::now();
        loop {
            match self.mapped.recv_timeout(Duration::from_millis(1)) {
                Ok(Ok(())) => break,
                Ok(Err(error)) => return Err(format!("the picture cannot be read back: {error}")),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("the picture was dropped by the GPU".into());
                }
                Err(RecvTimeoutError::Timeout) => {
                    if began.elapsed() > longest {
                        return Err("the GPU did not give the picture in time".into());
                    }
                    // Runs the map's callback once the GPU is done. A lost device is said by the
                    // callback too.
                    let _ = self.device.poll(wgpu::PollType::Poll);
                }
            }
        }
        let (width, height) = self.size;
        let tight = width as usize * 4;
        let mut rgba = Vec::with_capacity(tight * height as usize);
        {
            let padded = self
                .buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|error| format!("the picture cannot be read back: {error}"))?;
            for row in padded.chunks(self.row as usize) {
                rgba.extend_from_slice(&row[..tight]);
            }
        }
        self.buffer.unmap();
        Ok(Image {
            width,
            height,
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::{self, Hud};
    use crate::{Camera, Offscreen, Resolution, Scene};

    const WAIT: Duration = Duration::from_secs(60);

    #[test]
    fn a_picture_fits_inside_1920_by_1080_and_keeps_its_shape() {
        for (window, picture) in [
            ((1280, 720), (1280, 720)),
            ((1920, 1080), (1920, 1080)),
            ((2560, 1440), (1920, 1080)),
            ((3840, 2160), (1920, 1080)),
            // 21:9 and 16:10 keep their shape.
            ((3440, 1440), (1920, 804)),
            ((2560, 1600), (1728, 1080)),
            ((1, 4000), (1, 1080)),
        ] {
            assert_eq!(fit_within(window, PICTURE_MAX), picture, "{window:?}");
        }
    }

    #[test]
    fn a_much_larger_window_is_halved_before_it_is_fitted() {
        assert_eq!(steps((1920, 1080), (1920, 1080)), [(1920, 1080)]);
        assert_eq!(steps((3840, 2160), (1920, 1080)), [(1920, 1080)]);
        assert_eq!(
            steps((7680, 4320), (1920, 1080)),
            [(3840, 2160), (1920, 1080)]
        );
    }

    /// A camera that looks at the sky of an empty Planet, whose image is not one flat colour.
    fn camera() -> Camera {
        Camera::looking_at([0.0, 0.0, 2_000_100.0], [0.0, 5.0, 2_000_000.0])
    }

    /// What the window paints over the view: the hotbar, a panel, and lines where the Ghost and a
    /// crosshair would be.
    fn overlay_of(ctx: &egui::Context, size: (u32, u32)) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(size.0 as f32, size.1 as f32),
            )),
            ..Default::default()
        };
        let slots: Vec<String> = (1..=5).map(|i| format!("slot {i}")).collect();
        ctx.run_pass(input, |ctx| {
            egui::Window::new("panel").show(ctx, |ui| ui.label("debug panel"));
            let painter = ctx.layer_painter(egui::LayerId::background());
            let middle = ctx.content_rect().center();
            let stroke = egui::Stroke::new(3.0, egui::Color32::RED);
            painter.line_segment(
                [
                    middle - egui::vec2(20.0, 0.0),
                    middle + egui::vec2(20.0, 0.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    middle - egui::vec2(0.0, 20.0),
                    middle + egui::vec2(0.0, 20.0),
                ],
                stroke,
            );
            overlay::hud(
                ctx,
                Hud {
                    editing: true,
                    slots: &slots,
                    selected: 1,
                    status: "dig",
                    material: 1,
                    dig: Some(0.5),
                    stamina: Some(0.5),
                    palette: None,
                },
            );
        })
    }

    /// Paints egui's output over what the window shows, as the window does.
    fn paint(
        offscreen: &Offscreen,
        gui: &mut egui_wgpu::Renderer,
        ctx: &egui::Context,
        mut output: egui::FullOutput,
        size: (u32, u32),
    ) {
        let (device, queue) = offscreen.device_and_queue();
        for (id, deltas) in std::mem::take(&mut output.textures_delta.set) {
            for delta in deltas {
                gui.update_texture(device, queue, id, &delta);
            }
        }
        output.textures_delta.clear();
        let jobs = ctx.tessellate(output.shapes, output.pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [size.0, size.1],
            pixels_per_point: output.pixels_per_point,
        };
        let view = offscreen
            .window_texture()
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let commands = gui.update_buffers(device, queue, &mut encoder, &jobs, &screen);
        {
            let to = [Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })];
            let into = wgpu::RenderPassDescriptor {
                color_attachments: &to,
                ..Default::default()
            };
            let pass = encoder.begin_render_pass(&into); // untimed
            gui.render(&mut pass.forget_lifetime(), &jobs, &screen);
        }
        queue.submit(commands.into_iter().chain([encoder.finish()]));
    }

    /// The picture is the view drawn without the overlay, pixel for pixel, while the window has
    /// the hotbar, a panel and lines over it.
    #[test]
    fn the_picture_has_nothing_of_what_is_painted_over_the_view() {
        let (width, height) = (320, 200);
        let mut offscreen = Offscreen::new(width, height, &Scene::default()).unwrap();
        offscreen.draw_frame(&camera(), false, Duration::ZERO);
        let clean = offscreen.shown();
        assert!(
            clean.rgba.chunks(4).any(|pixel| pixel != &clean.rgba[..4]),
            "the view is not one flat colour, or this test would say nothing"
        );

        let ctx = egui::Context::default();
        let (device, _) = offscreen.device_and_queue();
        let mut gui = egui_wgpu::Renderer::new(device, IMAGE_FORMAT, Default::default());
        // egui only measures a window in its first pass, and shows it from the second.
        for _ in 0..2 {
            let output = overlay_of(&ctx, (width, height));
            paint(&offscreen, &mut gui, &ctx, output, (width, height));
        }
        let painted = offscreen.shown();
        let changed = painted
            .rgba
            .chunks(4)
            .zip(clean.rgba.chunks(4))
            .filter(|(a, b)| a != b)
            .count();
        assert!(changed > 500, "the overlay is on the window: {changed}");

        let picture = offscreen.capture(PICTURE_MAX).read(WAIT).unwrap();
        assert_eq!(picture, clean);
    }

    #[test]
    fn a_picture_of_a_larger_view_is_the_view_averaged_down() {
        let mut offscreen =
            Offscreen::with_resolution(Resolution::native(64, 40), &Scene::default()).unwrap();
        offscreen.draw_frame(&camera(), false, Duration::ZERO);
        let full = offscreen.shown();
        let picture = offscreen.capture((32, 20)).read(WAIT).unwrap();
        assert_eq!((picture.width, picture.height), (32, 20));
        for y in 0..20 {
            for x in 0..32 {
                for channel in 0..3 {
                    let at = |x: usize, y: usize| u32::from(full.rgba[(y * 64 + x) * 4 + channel]);
                    let mean = (at(2 * x, 2 * y)
                        + at(2 * x + 1, 2 * y)
                        + at(2 * x, 2 * y + 1)
                        + at(2 * x + 1, 2 * y + 1))
                        / 4;
                    let got = u32::from(picture.rgba[(y * 32 + x) * 4 + channel]);
                    assert!(got.abs_diff(mean) <= 1, "({x}, {y}): {got} is not {mean}");
                }
            }
        }
    }
}
