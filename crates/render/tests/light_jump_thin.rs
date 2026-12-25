//! A clock that jumps (#509), on features too thin for the bounce light's lattice to hit: a pixel
//! of one shows its own light of an earlier frame, which must not be the light before the jump.

use brick_store::{BrickStore, Material, VoxelCoord};
use render::daylight::DaySky;
use render::{Camera, Offscreen, Scene};

/// A floor with beams one Voxel thick over it, against the sky.
fn beams() -> Scene {
    const STONE: Material = Material(1);
    let mut store = BrickStore::new();
    for x in -40..40 {
        for z in -40..40 {
            store.set(VoxelCoord([x, -1, z]), Some(STONE));
        }
    }
    for (i, z) in (-36..=12).step_by(4).enumerate() {
        for x in -40..40 {
            store.set(VoxelCoord([x, 14 + 2 * i as i32, z]), Some(STONE));
        }
    }
    Scene::new(&store, None)
}

/// The brightest pixel of the bounce light that the last frame handed to the denoiser.
fn brightest(gpu: &mut Offscreen) -> f32 {
    gpu.read_frame_samples()
        .iter()
        .map(|[r, g, b, _]| 0.2126 * r + 0.7152 * g + 0.0722 * b)
        .fold(0.0, f32::max)
}

#[test]
fn a_thin_feature_shows_none_of_the_noons_light_after_a_jump_to_midnight() {
    let camera = Camera::looking_at([0.0, 6.0, 44.0], [0.0, 20.0, 0.0]);
    let mut gpu = Offscreen::new(96, 54, &beams()).unwrap();
    gpu.set_flat_ambient(false);
    gpu.set_gi_reach(render::GiReach::FLOOR);
    let mut frame = |time: f64, jumped: bool| {
        gpu.set_day_sky(DaySky::at(time), jumped);
        gpu.draw_upscaled(&camera);
        brightest(&mut gpu)
    };
    let noon = (0..8).map(|i| frame(0.5, i == 0)).fold(0.0, f32::max);
    let after: Vec<f32> = (0..12).map(|i| frame(0.0, i == 0)).collect();
    let settled = after[6..].iter().copied().fold(0.0, f32::max);
    println!("brightest: noon {noon:.3e}, midnight {after:.3?}");
    assert!(
        noon > 10.0 * settled,
        "the noon is not told from the midnight"
    );
    for (i, &light) in after.iter().enumerate() {
        assert!(
            light <= 3.0 * settled,
            "frame {i} after the jump: {light}, the midnight's is {settled}"
        );
    }
}
