//! Paging the bricks across several storage buffers must draw the same image, bit for bit, as one
//! page (#438). A test forces a tiny page size so a small scene spans three or four pages, on
//! the compute tracer and the Reference path tracer (and the hardware backend where the adapter
//! has ray queries).

mod common;

use brick_store::{Brick, BrickCoord, BrickStore, Material};
use render::lod::Bands;
use render::paging::ScenePaging;
use render::scene::{Bound, Part};
use render::{Camera, Image, Offscreen, Resolution, RtBackend, Scene, SceneUpdate};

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

/// Tiny pages for the streaming ring test: 16 KiB each, two of them. A ring scene's bricks
/// buffer starts at its 4096-word room (one page) and grows when the tree is streamed in; the
/// growth is capped at the two pages' address space, so the second page is added mid-stream and
/// holds live bricks the hardware backend's box pass reads.
const STREAM_PAGE_WORDS: usize = 4096;
const STREAM_PAGES: u32 = 2;

/// A full brick of Material 1 with a few Material 2 dots strictly inside it, so the level 0 brick
/// is mixed (34 words) while every coarse brick is one Material (0 words): the top level draws
/// nothing from the bricks buffer, and the level 0 bricks make it span two pages.
fn dotted_brick() -> Brick {
    let mut brick = Brick::AIR;
    for x in 0..8u8 {
        for y in 0..8u8 {
            for z in 0..8u8 {
                let dot = x % 2 == 0
                    && y % 2 == 0
                    && z % 2 == 0
                    && (2..=5).contains(&x)
                    && (2..=5).contains(&y)
                    && (2..=5).contains(&z);
                brick.set([x, y, z], Some(if dot { Material(2) } else { Material(1) }));
            }
        }
    }
    brick
}

/// Four 4 x 4 x 4 blocks of level 0 bricks, each one level 2 brick, spread over four level 0
/// regions: 256 held bricks (224 drawn as the interior of each block is buried), streamed from
/// the level 2 pyramid down. Every coarse brick is one Material, so the scene starts on one page
/// of mixed words and adds the second as the level 0 bricks arrive.
fn streaming_store() -> BrickStore {
    let mut store = BrickStore::new();
    let brick = dotted_brick();
    for block_x in 0..2 {
        for block_y in 0..2 {
            let (origin_x, origin_y) = (block_x * 8, block_y * 8);
            for x in 0..4 {
                for y in 0..4 {
                    for z in 0..4 {
                        store.insert(BrickCoord([origin_x + x, origin_y + y, z]), brick.clone());
                    }
                }
            }
        }
    }
    store.build_lod(2);
    store.stream_from(2);
    store
}

fn streaming_camera(at: [f64; 3]) -> Camera {
    Camera::looking_at(at, [48.0, 48.0, 16.0])
}

fn streaming_paging() -> ScenePaging {
    ScenePaging {
        page_words: STREAM_PAGE_WORDS,
        page_shift: STREAM_PAGE_WORDS.trailing_zeros(),
        pages: STREAM_PAGES,
        single_buffer_words: usize::MAX / 8,
        bricks_words: STREAM_PAGE_WORDS * STREAM_PAGES as usize,
        budget_words: STREAM_PAGE_WORDS * STREAM_PAGES as usize,
    }
}

/// A ring scene streamed in on tiny pages draws what the default layout draws at every step,
/// adds a page as the level 0 bricks arrive, has no holes, and the hardware backend's box pass
/// reads the added page (#438).
#[test]
fn a_streamed_ring_scene_adds_a_page_and_draws_as_the_default_layout_does() {
    let mut store = streaming_store();
    let camera = streaming_camera([48.0, 48.0, 160.0]);
    let bands = Bands::with_d0(128.0);
    let bound = Bound {
        centre: [48, 48, 16],
        radius: 256,
    };
    let paging = streaming_paging();
    let mut paged =
        Scene::rings_with_page_words(&store, camera.position, bands, bound, STREAM_PAGE_WORDS)
            .unwrap();
    paged.set_limits(paging.single_buffer_words, paging.bricks_words);
    let mut plain = Scene::rings(&store, camera.position, bands, bound).unwrap();
    assert_eq!(paged.holes(), 0);
    assert_eq!(plain.holes(), 0);
    assert_eq!(
        paged.bricks.len().div_ceil(STREAM_PAGE_WORDS),
        1,
        "the streamed scene starts on one page"
    );

    let resolution = Resolution::native(32, 32);
    let mut paged_gpu =
        Offscreen::with_paging(resolution, &paged, RtBackend::Compute, paging).unwrap();
    let mut plain_gpu = Offscreen::with_backend(resolution, &plain, RtBackend::Compute).unwrap();
    let start_bytes = paged_gpu.scene_bytes();
    assert_eq!(paged_gpu.buffer_generations(), [0; 4]);
    // The device has two pages and the scene is in one: the shaders have no page branch yet.
    assert_eq!(paged_gpu.shader_pages(), 1);
    assert_eq!(paged_gpu.render(&camera), plain_gpu.render(&camera));

    let mut pages = 1;
    let mut page_added = false;
    let mut updates = 0;
    loop {
        let wanted = paged.take_wanted();
        assert_eq!(
            wanted,
            plain.take_wanted(),
            "the layouts select the same bricks to stream"
        );
        if wanted.is_empty() {
            break;
        }
        for chunk in wanted.chunks(4) {
            for &(level, coord) in chunk {
                store.set_children_resident(level, coord);
            }
            let update = paged
                .arrive(&store, chunk)
                .unwrap()
                .expect("streamed bricks");
            let plain_update = plain
                .arrive(&store, chunk)
                .unwrap()
                .expect("streamed bricks");
            assert!(matches!(update, SceneUpdate::Rings(_)), "{update:?}");
            assert!(
                matches!(plain_update, SceneUpdate::Rings(_)),
                "{plain_update:?}"
            );
            paged_gpu.update_scene(&paged, &update).unwrap();
            plain_gpu.update_scene(&plain, &plain_update).unwrap();
            updates += 1;
            assert_eq!(paged.holes(), 0, "holes after update {updates}");
            assert_eq!(plain.holes(), 0, "holes in the default layout");

            let now = paged.bricks.len().div_ceil(STREAM_PAGE_WORDS);
            if now > pages {
                assert_eq!((pages, now), (1, 2), "one page added mid-stream");
                assert!(!page_added);
                assert_eq!(
                    paged_gpu.buffer_generations()[3],
                    1,
                    "the GPU made the added page once"
                );
                assert!(
                    paged_gpu.scene_bytes() > start_bytes,
                    "the added page takes GPU memory"
                );
                assert_eq!(
                    paged_gpu.render(&camera),
                    plain_gpu.render(&camera),
                    "after the page was added"
                );
                assert_eq!(
                    paged_gpu.shader_pages(),
                    2,
                    "the shaders were made again for the added page"
                );
                page_added = true;
                pages = now;
            }
        }
    }
    assert!(page_added, "the stream added a page");
    assert!(
        updates > 4,
        "the tree streamed over several updates: {updates}"
    );
    let live = paged.filled_words().1;
    assert!(
        live > STREAM_PAGE_WORDS,
        "live bricks are past the first page: {live} words of {STREAM_PAGE_WORDS}"
    );
    assert_eq!(paged.bricks_page_words(), STREAM_PAGE_WORDS);
    assert_eq!(paged.bricks.len(), STREAM_PAGE_WORDS * 2);
    assert_eq!(
        paged_gpu.render(&camera),
        plain_gpu.render(&camera),
        "the final streamed scene"
    );

    // A camera step out and back re-splits bricks on both pages in one update, so one uploaded
    // copy crosses the page boundary (the tracer splits it at the page), and the hardware box
    // pass reads the bricks on the added page.
    let far = [48.0, 48.0, 300.0];
    let update = paged
        .recentre(&store, far)
        .unwrap()
        .expect("moving out changes the bricks");
    let plain_update = plain
        .recentre(&store, far)
        .unwrap()
        .expect("moving out changes the bricks");
    paged_gpu.update_scene(&paged, &update).unwrap();
    plain_gpu.update_scene(&plain, &plain_update).unwrap();
    assert_eq!(paged.holes(), 0, "holes after moving out");

    let moved = [10.0, 48.0, 250.0];
    let moved_camera = streaming_camera(moved);
    let update = paged
        .recentre(&store, moved)
        .unwrap()
        .expect("moving back splits the bricks");
    let plain_update = plain
        .recentre(&store, moved)
        .unwrap()
        .expect("moving back splits the bricks");
    let SceneUpdate::Rings(patch) = &update else {
        panic!("the step patches the scene: {update:?}");
    };
    assert!(
        patch.copies().iter().any(|(part, range)| {
            *part == Part::Bricks
                && range.start / STREAM_PAGE_WORDS
                    != range.end.saturating_sub(1) / STREAM_PAGE_WORDS
        }),
        "a brick copy crosses the page boundary: {:?}",
        patch.copies()
    );
    paged_gpu.update_scene(&paged, &update).unwrap();
    plain_gpu.update_scene(&plain, &plain_update).unwrap();
    assert_eq!(paged.holes(), 0, "holes after the step");
    assert!(
        paged.filled_words().1 > STREAM_PAGE_WORDS,
        "live bricks are still on the added page"
    );
    assert_eq!(
        paged_gpu.render(&moved_camera),
        plain_gpu.render(&moved_camera),
        "the stepped streamed scene"
    );
    let img_ref_paged = paged_gpu.render_reference(&moved_camera, 1);
    let img_ref_plain = plain_gpu.render_reference(&moved_camera, 1);
    assert_eq!(
        img_ref_paged, img_ref_plain,
        "the stepped streamed scene's reference"
    );

    if common::hardware_runs("paging") {
        // Smaller than the compute image: the software Vulkan driver's ray queries cost seconds
        // a pixel, and the box pass builds every group's boxes for the whole scene at any size.
        let hardware_resolution = Resolution::native(16, 16);
        let mut paged_hw =
            Offscreen::with_paging(hardware_resolution, &paged, RtBackend::Hardware, paging)
                .unwrap();
        let mut plain_hw =
            Offscreen::with_backend(hardware_resolution, &plain, RtBackend::Hardware).unwrap();
        assert_eq!(
            paged_hw.render(&moved_camera),
            plain_hw.render(&moved_camera),
            "the hardware box pass reads the bricks on the added page"
        );
    }
}

/// A scene that needs more pages than the device has is an error, not quietly cut off to the
/// first pages' words (#438).
#[test]
fn a_scene_too_big_for_its_pages_is_an_error() {
    let scene = paged_scene();
    assert!(scene.bricks.len() > PAGE_WORDS * 2);
    let too_few = ScenePaging::for_test(PAGE_WORDS, 2);
    let built = Offscreen::with_paging(
        Resolution::native(32, 32),
        &scene,
        RtBackend::Compute,
        too_few,
    );
    assert!(
        built.is_err(),
        "a scene of {} words fit in two {PAGE_WORDS}-word pages",
        scene.bricks.len()
    );
}
