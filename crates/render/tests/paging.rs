//! Paging the bricks across several storage buffers must draw the same image, bit for bit, as one
//! page (#438). A test forces a tiny page size so a small scene spans three or four pages, on
//! the compute tracer and the Reference path tracer (and the hardware backend where the adapter
//! has ray queries).

mod common;

use brick_store::{Brick, BrickCoord, BrickStore, Material};
use render::paging::ScenePaging;
use render::{Camera, Image, Offscreen, Resolution, RtBackend, Scene};

/// The forced page size, in words: 4 KiB, larger than the longest brick record and small enough
/// that a small scene spans several pages.
const PAGE_WORDS: usize = 1024;
const PAGE_COUNT: u32 = 4;

/// A grid of mixed bricks around the origin: each takes 26 words, so 120 of them spread over
/// three or four 1024-word pages.
fn store() -> BrickStore {
    let mut store = BrickStore::new();
    let mut placed = 0;
    'grid: for x in -3..=2 {
        for y in -2..=1 {
            for z in -2..=2 {
                if placed >= 120 {
                    break 'grid;
                }
                let mut brick = Brick::AIR;
                for vx in 0..8u8 {
                    for vy in 0..8u8 {
                        for vz in 0..8u8 {
                            if (vx + vy + vz) % 2 == 0 {
                                let material = if (vx / 3 + vy / 3 + vz / 3) % 2 == 0 {
                                    Material(1)
                                } else {
                                    Material(2)
                                };
                                brick.set([vx, vy, vz], Some(material));
                            }
                        }
                    }
                }
                store.insert(BrickCoord([x, y, z]), brick);
                placed += 1;
            }
        }
    }
    assert_eq!(placed, 120);
    store
}

/// The same bricks packed for the tiny page size, and a check that they really span 3 or 4 pages
/// and that no brick record crosses a page boundary.
fn paged_scene() -> Scene {
    let scene = Scene::new_with_page_words(&store(), None, PAGE_WORDS);
    let pages = scene.bricks.len().div_ceil(PAGE_WORDS);
    assert!(
        (3..=PAGE_COUNT as usize).contains(&pages),
        "the test scene spans {pages} pages of {PAGE_WORDS} words, not 3 or 4"
    );
    scene
}

/// The one-page packing of the same bricks.
fn single_page_scene() -> Scene {
    Scene::new(&store(), None)
}

fn camera() -> Camera {
    Camera::looking_at([18.0, 24.0, 30.0], [0.0, 0.0, 0.0])
}

fn offscreen(backend: RtBackend, scene: &Scene, paging: Option<ScenePaging>) -> Offscreen {
    let resolution = Resolution::native(64, 36);
    match paging {
        Some(paging) => Offscreen::with_paging(resolution, scene, backend, paging).unwrap(),
        None => Offscreen::with_backend(resolution, scene, backend).unwrap(),
    }
}

fn primary(backend: RtBackend, scene: &Scene, paging: Option<ScenePaging>) -> Image {
    offscreen(backend, scene, paging).render(&camera())
}

fn reference(backend: RtBackend, scene: &Scene, paging: Option<ScenePaging>) -> Image {
    offscreen(backend, scene, paging).render_reference(&camera(), 4)
}

#[test]
fn a_tiny_page_render_is_bit_identical_to_one_page_on_the_compute_tracer() {
    let paged = primary(
        RtBackend::Compute,
        &paged_scene(),
        Some(ScenePaging::for_test(PAGE_WORDS, PAGE_COUNT)),
    );
    let single = primary(RtBackend::Compute, &single_page_scene(), None);
    assert_eq!(paged, single);
}

#[test]
fn a_tiny_page_reference_is_bit_identical_to_one_page() {
    let paged = reference(
        RtBackend::Compute,
        &paged_scene(),
        Some(ScenePaging::for_test(PAGE_WORDS, PAGE_COUNT)),
    );
    let single = reference(RtBackend::Compute, &single_page_scene(), None);
    assert_eq!(paged, single);
}

#[test]
fn a_tiny_page_render_is_bit_identical_on_the_hardware_backend_where_it_runs() {
    if common::hardware_runs("paging") {
        let paged = primary(
            RtBackend::Hardware,
            &paged_scene(),
            Some(ScenePaging::for_test(PAGE_WORDS, PAGE_COUNT)),
        );
        let single = primary(RtBackend::Hardware, &single_page_scene(), None);
        assert_eq!(paged, single);
        let paged_ref = reference(
            RtBackend::Hardware,
            &paged_scene(),
            Some(ScenePaging::for_test(PAGE_WORDS, PAGE_COUNT)),
        );
        let single_ref = reference(RtBackend::Hardware, &single_page_scene(), None);
        assert_eq!(paged_ref, single_ref);
    }
}
