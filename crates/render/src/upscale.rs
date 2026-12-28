//! The temporal upscaler (TAAU): the CPU side of `shaders/upscale.wgsl`.
//!
//! Primary visibility traces at the internal resolution, with the sample of each pixel moved to
//! a different point in it every frame (jitter). The upscale pass then builds the output image
//! from the current samples and a history of the output, reprojected to where the camera has
//! moved to and clamped to the colours of the new samples around it. Since #399 it also writes
//! the history's surface depth, tests the 5x5 footprint around the reprojection against the
//! current surface (range and plane tests), shortens and tightens the history by camera motion,
//! and resets it on a teleport, so close objects do not ghost under fast camera motion.
//! This is the decision of #10 (1280x720 traced for 1440p), and the pass that later stages
//! (shadows, GI, denoise) plug in next to.
//!
//! What lives here is what does not need a GPU: how big the two images are, which point of the
//! pixel each frame traces, and when the history is valid.

use bytemuck::{Pod, Zeroable};

use crate::camera::{Camera, CameraUniform};
use crate::debug_view::DebugView;
use crate::profiler::Profiler;
use crate::shaders;
use crate::tracer::{
    HISTORY_DEPTH_FORMAT, HISTORY_FORMAT, IMAGE_FORMAT, Target, buffer_binding, layout_entry,
    storage_texture,
};

/// How big the traced image and the presented one are. They are independent: the upscaler
/// resamples one to the other, whatever their sizes (their aspect ratios should agree). The
/// reference path tracer traces at the internal size and needs no upscaling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resolution {
    /// What primary visibility traces, and the G-buffer's size.
    pub internal: (u32, u32),
    /// What is presented.
    pub output: (u32, u32),
}

/// The share of the output's width and height that is traced: half per axis, 1280x720 for 1440p
/// (#10).
pub const DEFAULT_SCALE: f32 = 0.5;

impl Resolution {
    /// Traced at the size it is presented at.
    pub fn native(width: u32, height: u32) -> Self {
        Self {
            internal: (width, height),
            output: (width, height),
        }
    }

    /// Presented at `output`, traced at `scale` of it in each direction (at least one pixel).
    pub fn scaled(output: (u32, u32), scale: f32) -> Self {
        let scaled = |n: u32| ((n as f32 * scale).round() as u32).max(1);
        Self {
            internal: (scaled(output.0), scaled(output.1)),
            output,
        }
    }
}

/// Samples before the sequence of jitter offsets repeats.
const JITTER_PERIOD: u32 = 16;

/// A camera jump further than this between frames, in Voxels (50 m), is a teleport: the history
/// starts over rather than carry a reprojection across it.
const TELEPORT_VOXELS: f64 = 50.0 * brick_store::VOXELS_PER_METRE;

/// Index `index` of the Halton sequence in `base`: a number in `0..1` that fills the interval
/// evenly however many have been taken.
fn halton(mut index: u32, base: u32) -> f32 {
    let (mut scale, mut value) = (1.0, 0.0);
    while index > 0 {
        scale /= base as f32;
        value += scale * (index % base) as f32;
        index /= base;
    }
    value
}

/// Where in its pixel the sample of frame `frame` (counting from the last reset of the history)
/// is traced, from (0, 0) at the top left to (1, 1). Frame 0, which has no history to fill in
/// the rest, is traced at the centre, so it is plain primary visibility. The others follow the
/// Halton sequence (2, 3), which repeats every [`JITTER_PERIOD`] frames.
pub fn jitter(frame: u32) -> [f32; 2] {
    if frame == 0 {
        return [0.5; 2];
    }
    let index = (frame - 1) % JITTER_PERIOD + 1;
    [halton(index, 2), halton(index, 3)]
}

/// `Upscale` in `upscale.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct UpscaleUniform {
    camera: CameraUniform,
    /// The camera of the frame before: the one the history is of.
    previous: CameraUniform,
    /// How far this camera is from that one, in Voxels; the fourth lane is unused. The CPU takes
    /// the difference in f64, so it is exact wherever on the Planet the camera is.
    shift: [f32; 4],
    /// Where in its pixel the traced sample is, then two unused.
    jitter: [f32; 4],
    /// Where in its pixel the previous frame's traced sample was, for reconstructing the history
    /// pixel's hit point when the history depth is tested against the current surface (#399).
    previous_jitter: [f32; 4],
    /// 1 if there is a history to use, 0 on the first frame; then the debug view; then 1 while the
    /// light is settling after an Edit (the history is kept short); then 1 if the camera moved
    /// since the last frame (0 for a still camera, whose history is not geometry-tested).
    params: [u32; 4],
}

/// What the upscaler remembers from frame to frame, and decides about the next.
#[derive(Debug, Default)]
pub(crate) struct History {
    /// What the history is of, if it is of anything.
    resolution: Option<Resolution>,
    /// The camera of the last frame in it.
    previous: Option<Camera>,
    /// Frames in it, which also picks the jitter of the next.
    frames: u32,
    /// Which of the target's two history images holds the last frame.
    latest: usize,
}

/// One frame's share of the upscaler's inputs.
pub(crate) struct Frame {
    uniform: UpscaleUniform,
    /// Frames of the history before this one.
    frames: u32,
    /// The history image to read, and the one to write: 0 or 1.
    read: usize,
    write: usize,
}

impl Frame {
    /// Says that the light is settling after an Edit (the radiance cache's boost, [`crate::tracer::Tracer::edit_made`]): the
    /// upscaler keeps a short history this frame, so that the new light is not averaged away over
    /// the 16 frames of a long one, which is most of the half second a dig takes to show.
    pub fn light_settling(&mut self, settling: bool) {
        self.uniform.params[2] = u32::from(settling);
    }

    /// The camera of the frame, as the shader reads it.
    pub(crate) fn camera(&self) -> CameraUniform {
        self.uniform.camera
    }

    /// The camera of the frame before, whose image the history is.
    pub(crate) fn previous(&self) -> CameraUniform {
        self.uniform.previous
    }

    /// How far the camera is from the previous one, in Voxels, as the shader reads it.
    pub(crate) fn shift(&self) -> [f32; 4] {
        self.uniform.shift
    }

    /// Whether there is a history to carry on from (0 on the first frame, and after a reset).
    pub(crate) fn has_history(&self) -> bool {
        self.uniform.params[0] != 0
    }

    /// Whether the image of this frame is sharpened: the lit image with a history.
    fn sharpens(&self) -> bool {
        self.has_history() && self.uniform.params[1] == DebugView::Lit.index()
    }

    /// The history image to read.
    pub(crate) fn read(&self) -> usize {
        self.read
    }

    /// The history image to write.
    pub(crate) fn write(&self) -> usize {
        self.write
    }

    /// Where in its pixel the frame is traced.
    pub fn jitter(&self) -> [f32; 2] {
        [self.uniform.jitter[0], self.uniform.jitter[1]]
    }

    /// Which frame of the history this is, from 0 at its start: the index of Primary's sun
    /// samples (#52), so that a frame after the history started over has the samples of a first
    /// frame, whatever came before.
    pub fn sun_sample(&self) -> u32 {
        self.frames
    }
}

impl History {
    /// Starts a frame at `resolution` from `camera`. The history starts over if the sizes
    /// changed, or if `temporal` is false: a debug view shows what the tracer drew, and its
    /// colours are not a history to carry on from.
    pub fn begin(&mut self, resolution: Resolution, camera: &Camera, view: DebugView) -> Frame {
        let temporal = matches!(view, DebugView::Lit | DebugView::HistoryLength);
        let teleported = self.previous.is_some_and(|previous| {
            let d2: f64 = (0..3)
                .map(|a| (camera.position[a] - previous.position[a]).powi(2))
                .sum();
            d2 > TELEPORT_VOXELS * TELEPORT_VOXELS
        });
        if !temporal || self.resolution != Some(resolution) || teleported {
            *self = Self::default();
        }
        let previous = self.previous.unwrap_or(*camera);
        let shift: [f32; 3] =
            std::array::from_fn(|a| (camera.position[a] - previous.position[a]) as f32);
        let [x, y] = jitter(self.frames);
        let [px, py] = jitter(self.frames.saturating_sub(1));
        let moved = self.previous.is_some_and(|p| p != *camera);
        let frame = Frame {
            frames: self.frames,
            uniform: UpscaleUniform {
                camera: camera.uniform(),
                previous: previous.uniform(),
                shift: [shift[0], shift[1], shift[2], 0.0],
                jitter: [x, y, 0.0, 0.0],
                previous_jitter: [px, py, 0.0, 0.0],
                params: [
                    u32::from(self.previous.is_some()),
                    view.index(),
                    0,
                    u32::from(moved),
                ],
            },
            read: self.latest,
            write: 1 - self.latest,
        };
        if temporal {
            self.resolution = Some(resolution);
            self.previous = Some(*camera);
            self.frames = self.frames.saturating_add(1);
            self.latest = frame.write;
        }
        frame
    }

    /// Forgets the history: the next frame is the first.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// How strongly the upscaled image is sharpened in the game, from 0 (none) to 1 (RCAS's
/// strongest): picked from 0.25, 0.5 and 0.85 for #489; near Voxels are crisper than at 0.25 and
/// far foliage is not roughened as at 0.85.
pub const SHARPENING: f32 = 0.5;

/// The upscale pass: the compute pipeline of `upscale.wgsl` over the traced image, the G-buffer's
/// distances and the history.
pub(crate) struct UpscalePass {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    /// Bilinear, clamped to the edge.
    sampler: wgpu::Sampler,
    /// `sharpen.wgsl`, run over the history just written, in the same timed pass.
    sharpen: wgpu::ComputePipeline,
    sharpen_layout: wgpu::BindGroupLayout,
    sharpen_uniform: wgpu::Buffer,
}

impl UpscalePass {
    pub fn new(device: &wgpu::Device) -> Self {
        let texture = |binding, sample_type| {
            layout_entry(
                binding,
                wgpu::BindingType::Texture {
                    sample_type,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            )
        };
        let loaded = wgpu::TextureSampleType::Float { filterable: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("upscale"),
            entries: &[
                layout_entry(0, buffer_binding(wgpu::BufferBindingType::Uniform)),
                texture(1, loaded),
                texture(2, wgpu::TextureSampleType::Uint),
                // The history is read through the sampler, a few bilinear taps standing in for
                // sixteen texels, and for its alpha, the frames it has been through, as a texel.
                texture(3, wgpu::TextureSampleType::Float { filterable: true }),
                layout_entry(4, storage_texture(HISTORY_FORMAT)),
                layout_entry(5, storage_texture(IMAGE_FORMAT)),
                layout_entry(
                    6,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                // The previous frame's surface depth, to reject the history where the surface
                // changed at fast motion; and this frame's, written with its colour. R32Float:
                // 8 bytes an output pixel for the ping-pong pair (#399).
                texture(7, loaded),
                layout_entry(8, storage_texture(HISTORY_DEPTH_FORMAT)),
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("upscale"),
            source: wgpu::ShaderSource::Wgsl(shaders::UPSCALE.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("upscale"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("upscale"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("upscale_pass"),
            compilation_options: Default::default(),
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("upscale"),
            size: size_of::<UpscaleUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("upscale"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let sharpen_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sharpen"),
            entries: &[
                texture(0, loaded),
                layout_entry(1, storage_texture(IMAGE_FORMAT)),
                layout_entry(2, buffer_binding(wgpu::BufferBindingType::Uniform)),
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sharpen"),
            source: wgpu::ShaderSource::Wgsl(shaders::SHARPEN.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sharpen"),
            bind_group_layouts: &[Some(&sharpen_layout)],
            immediate_size: 0,
        });
        let sharpen = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("sharpen"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("sharpen_pass"),
            compilation_options: Default::default(),
            cache: None,
        });
        let sharpen_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sharpen"),
            size: size_of::<[f32; 4]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            uniform,
            sampler,
            sharpen,
            sharpen_layout,
            sharpen_uniform,
        }
    }

    /// Records the pass for `frame`: the lit image and G-buffer of `target` and the
    /// history in, the image and the next history out; then, at a `sharpening` above 0, the image
    /// again from that history, sharpened. Timed by `profiler` as `upscale`.
    #[allow(clippy::too_many_arguments)]
    pub fn encode(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        profiler: &mut Profiler,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Frame,
        target: &Target,
        sharpening: f32,
    ) {
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&frame.uniform));
        fn view(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            }
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("upscale"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.uniform.as_entire_binding(),
                },
                view(1, &target.lit().view),
                view(2, &target.gbuffer().view),
                view(3, &target.history(frame.read).view),
                view(4, &target.history(frame.write).view),
                view(5, &target.image().view),
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                view(7, &target.history_depth(frame.read).view),
                view(8, &target.history_depth(frame.write).view),
            ],
        });
        let (width, height) = target.resolution().output;
        let mut pass = profiler.compute_pass(encoder, "upscale");
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        // A first frame is plain primary visibility, and a debug view's colours are not to be
        // altered.
        if sharpening <= 0.0 || !frame.sharpens() {
            return;
        }
        queue.write_buffer(
            &self.sharpen_uniform,
            0,
            bytemuck::bytes_of(&[sharpening, 0.0, 0.0, 0.0]),
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sharpen"),
            layout: &self.sharpen_layout,
            entries: &[
                view(0, &target.history(frame.write).view),
                view(1, &target.image().view),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.sharpen_uniform.as_entire_binding(),
                },
            ],
        });
        pass.set_pipeline(&self.sharpen);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RES: Resolution = Resolution {
        internal: (4, 4),
        output: (8, 8),
    };

    fn camera() -> Camera {
        Camera::looking_at([0.0, 0.0, 5.0], [0.0, 0.0, 0.0])
    }

    #[test]
    fn the_first_frame_is_traced_at_the_centre_of_its_pixels() {
        assert_eq!(jitter(0), [0.5, 0.5]);
    }

    #[test]
    fn the_jitter_stays_inside_the_pixel_and_covers_it_evenly() {
        let offsets: Vec<[f32; 2]> = (1..=JITTER_PERIOD).map(jitter).collect();
        assert!(
            offsets
                .iter()
                .all(|o| o.iter().all(|c| (0.0..1.0).contains(c)))
        );
        for axis in 0..2 {
            let mean = offsets.iter().map(|o| o[axis]).sum::<f32>() / JITTER_PERIOD as f32;
            assert!((mean - 0.5).abs() < 0.05, "axis {axis}: mean {mean}");
        }
        // No two frames of a period sample the same point.
        for (i, a) in offsets.iter().enumerate() {
            assert!(offsets[i + 1..].iter().all(|b| a != b));
        }
    }

    #[test]
    fn the_jitter_repeats_after_a_period_without_going_back_to_the_centre() {
        assert_eq!(jitter(1), jitter(1 + JITTER_PERIOD));
        assert_eq!(jitter(JITTER_PERIOD), jitter(2 * JITTER_PERIOD));
        assert_ne!(jitter(JITTER_PERIOD + 1), jitter(0));
    }

    #[test]
    fn scaling_by_half_gives_the_internal_resolution_behind_1440p() {
        let resolution = Resolution::scaled((2560, 1440), DEFAULT_SCALE);
        assert_eq!(resolution.internal, (1280, 720));
        assert_eq!(resolution.output, (2560, 1440));
        assert_eq!(Resolution::scaled((3, 1), 0.1).internal, (1, 1));
        assert_eq!(Resolution::native(64, 36).internal, (64, 36));
    }

    #[test]
    fn the_first_frame_has_no_history_and_the_next_has() {
        let mut history = History::default();
        let first = history.begin(RES, &camera(), DebugView::Lit);
        assert_eq!(first.uniform.params[0], 0);
        assert_eq!(first.uniform.jitter[..2], [0.5, 0.5]);
        let second = history.begin(RES, &camera(), DebugView::Lit);
        assert_eq!(second.uniform.params[0], 1);
        assert_eq!(second.uniform.jitter[..2], jitter(1));
    }

    #[test]
    fn the_two_history_images_take_turns() {
        let mut history = History::default();
        let frames: Vec<_> = (0..4)
            .map(|_| history.begin(RES, &camera(), DebugView::Lit))
            .collect();
        let reads: Vec<usize> = frames.iter().map(|f| f.read).collect();
        let writes: Vec<usize> = frames.iter().map(|f| f.write).collect();
        assert_eq!(reads, [0, 1, 0, 1]);
        assert_eq!(writes, [1, 0, 1, 0]);
    }

    #[test]
    fn the_previous_camera_is_the_one_of_the_frame_before_and_the_shift_is_how_far_this_one_moved()
    {
        let mut history = History::default();
        let mut moved = camera();
        history.begin(RES, &moved, DebugView::Lit);
        moved.position = [2.0, -1.0, 5.5];
        let frame = history.begin(RES, &moved, DebugView::Lit);
        assert_eq!(frame.uniform.shift, [2.0, -1.0, 0.5, 0.0]);
        assert_eq!(frame.uniform.previous, camera().uniform());
    }

    #[test]
    fn a_teleport_starts_the_history_over() {
        let mut history = History::default();
        let mut cam = camera();
        history.begin(RES, &cam, DebugView::Lit);
        history.begin(RES, &cam, DebugView::Lit);
        let before = history.frames;
        cam.position[0] += TELEPORT_VOXELS + 1.0;
        let frame = history.begin(RES, &cam, DebugView::Lit);
        assert_eq!(
            frame.uniform.params[0], 0,
            "the teleport frame has no history"
        );
        assert_eq!(frame.uniform.jitter[..2], [0.5, 0.5]);
        assert!(history.frames < before);
        // A step below the threshold keeps the history.
        let mut history = History::default();
        let mut cam = camera();
        history.begin(RES, &cam, DebugView::Lit);
        cam.position[0] += TELEPORT_VOXELS - 1.0;
        let frame = history.begin(RES, &cam, DebugView::Lit);
        assert_eq!(frame.uniform.params[0], 1);
    }

    #[test]
    fn the_previous_jitter_is_the_frame_before_and_a_still_camera_is_not_moved() {
        let mut history = History::default();
        let first = history.begin(RES, &camera(), DebugView::Lit);
        assert_eq!(first.uniform.params[3], 0);
        let second = history.begin(RES, &camera(), DebugView::Lit);
        assert_eq!(second.uniform.previous_jitter[..2], jitter(0));
        assert_eq!(second.uniform.params[3], 0, "a still camera is not moved");
        let mut moved = camera();
        moved.position[0] += 1.0;
        let third = history.begin(RES, &moved, DebugView::Lit);
        assert_eq!(third.uniform.previous_jitter[..2], jitter(1));
        assert_eq!(third.uniform.params[3], 1);
    }

    #[test]
    fn a_new_size_starts_the_history_over() {
        let mut history = History::default();
        history.begin(RES, &camera(), DebugView::Lit);
        let other = Resolution::native(8, 8);
        let frame = history.begin(other, &camera(), DebugView::Lit);
        assert_eq!(frame.uniform.params[0], 0);
        assert_eq!(frame.uniform.jitter[..2], [0.5, 0.5]);
    }

    #[test]
    fn a_debug_view_has_no_history_and_leaves_none_behind() {
        let mut history = History::default();
        history.begin(RES, &camera(), DebugView::Lit);
        history.begin(RES, &camera(), DebugView::Lit);
        let normals = history.begin(RES, &camera(), DebugView::Normals);
        assert_eq!(normals.uniform.params[0], 0);
        assert_eq!(normals.uniform.jitter[..2], [0.5, 0.5]);
        // Back to the lit image: it starts afresh rather than from the debug view's colours.
        let lit = history.begin(RES, &camera(), DebugView::Lit);
        assert_eq!(lit.uniform.params[0], 0);
    }

    #[test]
    fn the_history_length_view_keeps_the_history_it_shows() {
        let mut history = History::default();
        history.begin(RES, &camera(), DebugView::Lit);
        let frame = history.begin(RES, &camera(), DebugView::HistoryLength);
        assert_eq!(frame.uniform.params[0], 1);
        assert_eq!(frame.uniform.params[1], DebugView::HistoryLength.index());
    }
}
