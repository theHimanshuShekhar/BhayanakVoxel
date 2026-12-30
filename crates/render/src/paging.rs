//! Paging the bricks buffer across several storage-buffer bindings (#438).
//!
//! wgpu clamps a storage-buffer binding to 2 GiB - 1 bytes, and the drivers add lower caps on top:
//! AMD will not allocate a buffer over 2 GiB, and Intel Arc binds at most 1 GiB - 4. The bricks
//! buffer is about 97% of the scene's bytes and grows with the camera's LOD bias, so before paging
//! a scene could not pass about 2 GiB on NVIDIA and AMD, or about 1 GiB on Arc: `storage_buffer`
//! and `grow` returned an error instead of lowering detail.
//!
//! A [`ScenePaging`] is the device's page layout and the scene budget that follows from it:
//!
//! * a page is a power of two number of words, at most [`MAX_PAGE_BYTES`] (1 GiB), the device's
//!   `max_storage_buffer_binding_size` and its `max_buffer_size`, and at least [`MIN_PAGE_BYTES`]
//!   (128 MiB) where the device allows it;
//! * the page count is the one that holds the profile's scene budget, clamped to the storage
//!   bindings the shaders have left in `max_storage_buffers_per_shader_stage` and to the 2^31-word
//!   addressing ceiling (bit 31 of a `brick_refs` word is `SOLID_FLAG`). There are no more than
//!   one page for the low end's 512 MiB, four 1 GiB pages for the default profile's 4 GiB, and
//!   eight 512 MiB pages on Arc;
//! * each page is its own buffer of at most 1 GiB, so `max_buffer_size` caps a page and the
//!   unpaged buffers, not the sum of the pages (AMD gets 4 GiB of 1 GiB pages, not 2 GiB);
//! * the scene's budget is the profile's budget ([`machine::Profile::scene_budget`]), capped by
//!   the addressable page space (`page size * pages`) and less the spare room growth needs: a
//!   buffer that fills grows by a quarter of its length, so the budget reserves a fifth of the cap
//!   for that growth. The address space can be bigger than the budget, which leaves the ring
//!   scene's reserve room instead of hitting a buffer limit before the budget's coarsening does.
//!
//! The shaders pick a page from the high bits of the brick's word offset and the rest is the word's
//! index in the page (`brick_word` in `trace.wgsl`). A shader compiled for one page reads the
//! buffer directly, with no shift, mask or compare, and the tracing shaders are compiled for the
//! pages the scene has *made*, not the pages the device could hold ([`ScenePaging::shader_pages`],
//! #460): a scene under 1 GiB reads page 0 with no page branch on every device, and the pipelines
//! are made again when the scene grows into another page (the bind group layout always has every
//! page's binding). The scene's CPU packer lays bricks out so that
//! no brick crosses a page boundary; its layout is padded at [`DEFAULT_PAGE_WORDS`] (128 MiB) so
//! every page layout at or above the floor is aligned with it. A test can force a tiny page layout
//! through [`ScenePaging::for_test`] to exercise several pages on a small scene, and
//! `BHAYANAK_BRICK_PAGE_MIB` (a power-of-two MiB from 128 to 1024 that the device can bind) forces
//! a smaller device page for streaming runs on a big card.

use machine::Profile;

/// The ceiling on one brick page: 1 GiB, from #438 and the hardware research of 2026-12-16.
pub const MAX_PAGE_BYTES: u64 = machine::GIB;
/// The floor on one brick page: 128 MiB, the smallest `maxStorageBufferRange` common drivers report
/// (older Intel drivers).
pub const MIN_PAGE_BYTES: u64 = 128 * machine::MIB;
/// The most words the paged bricks can address: a `brick_refs` word uses bit 31 for `SOLID_FLAG`,
/// so a brick's word offset is below 2^31 (/ 8 GiB of words).
pub const ADDRESS_LIMIT_WORDS: usize = 1 << 31;
/// Storage buffers the heaviest shader binds besides the brick pages: table, regions, brick refs
/// (group 0), the Material table, sky CDF, emitters and the radiance cache (group 1), and the
/// hardware backend's instances and box pool (group 2). A test counts this from naga's reflection
/// of the shaders.
pub const OTHER_STORAGE_BINDINGS: u32 = 9;
/// The word layout the CPU scene packer pads at by default: 128 MiB in bytes.
pub const DEFAULT_PAGE_WORDS: usize = (MIN_PAGE_BYTES / 4) as usize;
/// The environment variable that forces a smaller brick page for streaming runs on a big card, in
/// MiB: a power of two from 128 to 1024, no bigger than the device can bind. Anything else is
/// warned about and ignored.
pub const ENV_BRICK_PAGE_MIB: &str = "BHAYANAK_BRICK_PAGE_MIB";
/// The environment variable that caps the number of brick pages the shaders declare, for A/B runs
/// of what the page chain in `brick_word` costs on a device (the hardware backend's candidates
/// read bricks through it): `BHAYANAK_BRICK_PAGES=1` compiles the one-page shaders, with no shift,
/// mask or compare, and the scene's budget follows the smaller address space. A diagnostic: a
/// scene that needs more pages than this fails to load rather than coarsening past the budget.
/// Anything but a whole number from 1 up is warned about and ignored.
pub const ENV_BRICK_PAGES: &str = "BHAYANAK_BRICK_PAGES";

/// The device's brick page layout and the scene budget that fits it (#438).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScenePaging {
    /// Words in one page; a power of two.
    pub page_words: usize,
    /// log2 of `page_words`, the shift that picks the page from a brick word offset.
    pub page_shift: u32,
    /// How many pages the shaders declare and bind.
    pub pages: u32,
    /// The most words one unpaged scene buffer (table, regions, brick refs) may have.
    pub single_buffer_words: usize,
    /// The most words the paged bricks may address (`page_words * pages`), and so the most the
    /// scene's CPU copy of `bricks` may be.
    pub bricks_words: usize,
    /// The scene's budget in words of its buffers in use, after reserving growth room. The scene
    /// thread coarsens the LOD bands at it, as it does at the RAM store's budget.
    pub budget_words: usize,
}

impl ScenePaging {
    /// The paging for `profile` on a device with `limits`.
    pub fn new(profile: &Profile, limits: &wgpu::Limits) -> Self {
        Self::compute(profile, limits, None, None)
    }

    /// [`ScenePaging::new`], with the `BHAYANAK_BRICK_PAGE_MIB` and `BHAYANAK_BRICK_PAGES` debug
    /// overrides read.
    pub fn for_device(profile: &Profile, limits: &wgpu::Limits) -> Self {
        let requested = std::env::var(ENV_BRICK_PAGE_MIB)
            .ok()
            .and_then(|text| parse_page_override(&text, limits));
        let cap = std::env::var(ENV_BRICK_PAGES)
            .ok()
            .and_then(|text| parse_pages_cap(&text));
        Self::compute(profile, limits, requested, cap)
    }

    fn compute(
        profile: &Profile,
        limits: &wgpu::Limits,
        page_bytes_override: Option<u64>,
        pages_cap: Option<usize>,
    ) -> Self {
        // A page is at most the override, 1 GiB, the device's binding range and its allocation size,
        // and a power of two words so the shader's page is the word offset's high bits.
        let page_bytes = page_bytes_override.unwrap_or_else(|| {
            limits
                .max_storage_buffer_binding_size
                .min(limits.max_buffer_size)
                .min(MAX_PAGE_BYTES)
        });
        let page_words = largest_power_of_two_words(page_bytes).max(1);
        let page_shift = page_words.trailing_zeros();
        let single_buffer_words = (limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size)
            / 4) as usize;
        let bind_room = limits
            .max_storage_buffers_per_shader_stage
            .saturating_sub(OTHER_STORAGE_BINDINGS)
            .max(1) as usize;
        let address_pages = (ADDRESS_LIMIT_WORDS / page_words).max(1);
        let profile_words = (profile.scene_budget() / 4) as usize;
        let wanted_pages = profile_words.div_ceil(page_words).max(1);
        let pages = wanted_pages
            .min(bind_room)
            .min(address_pages)
            .min(pages_cap.unwrap_or(usize::MAX))
            .max(1);
        let bricks_words = page_words.saturating_mul(pages);
        assert!(
            bricks_words <= ADDRESS_LIMIT_WORDS,
            "bricks address space of {bricks_words} words passes the 2^31-word ceiling"
        );
        let device_cap_words = profile_words.min(bricks_words);
        // Growth adds a quarter of a buffer; reserve a fifth of the cap for it.
        let spare_words = device_cap_words.div_ceil(5);
        let budget_words = device_cap_words.saturating_sub(spare_words).max(1);
        Self {
            page_words,
            page_shift,
            pages: pages as u32,
            single_buffer_words,
            bricks_words,
            budget_words,
        }
    }

    /// What the tracing shaders are made for when `active` pages of the scene exist: no more than
    /// the device's pages, and at least one. The bind group layout always has every page's
    /// binding, whatever the shaders declare.
    pub fn shader_pages(&self, active: u32) -> ShaderPages {
        ShaderPages {
            page_shift: self.page_shift,
            pages: active.clamp(1, self.pages),
        }
    }

    /// A forced layout for a test of paging: `page_words` is a power of two, at least 1024 words
    /// (4 KiB, larger than the longest brick record); `pages` is at least 1 and the total address
    /// space is at most [`ADDRESS_LIMIT_WORDS`]. The budget is the whole addressable bricks space
    /// minus growth room.
    pub fn for_test(page_words: usize, pages: u32) -> Self {
        assert!(
            page_words.is_power_of_two(),
            "{page_words} is not a power of two"
        );
        assert!(
            page_words >= 1024,
            "a page must hold the longest brick record"
        );
        assert!(pages >= 1, "{pages} pages");
        let bricks_words = page_words
            .checked_mul(pages as usize)
            .expect("page address space overflows");
        assert!(
            bricks_words <= ADDRESS_LIMIT_WORDS,
            "{pages} pages too many"
        );
        Self {
            page_words,
            page_shift: page_words.trailing_zeros(),
            pages,
            single_buffer_words: usize::MAX / 8,
            bricks_words,
            budget_words: bricks_words - bricks_words.div_ceil(5),
        }
    }

    /// Bytes in one page.
    pub fn page_bytes(&self) -> u64 {
        self.page_words as u64 * 4
    }

    /// The most words of the bricks the pages address.
    pub fn bricks_limit_words(&self) -> usize {
        self.bricks_words
    }
}

/// The pages a shader module is made for: [`ScenePaging::shader_pages`]. A shader of one page reads
/// the brick buffer directly, with no shift, mask or compare; one of more picks the page of each
/// read from the high bits of the word offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShaderPages {
    /// log2 of the words in a page.
    pub page_shift: u32,
    /// How many pages the shader declares, from 1.
    pub pages: u32,
}

/// The page size in bytes that `BHAYANAK_BRICK_PAGE_MIB` asks for, if it is a power-of-two
/// number of MiB from [`MIN_PAGE_BYTES`] to [`MAX_PAGE_BYTES`] that this device can bind.
fn parse_page_override(text: &str, limits: &wgpu::Limits) -> Option<u64> {
    let mib = text.trim().parse::<u64>().ok();
    match mib {
        Some(mib) if mib.is_power_of_two() => {
            let bytes = mib.checked_mul(machine::MIB);
            let allowed = bytes.is_some_and(|bytes| {
                (MIN_PAGE_BYTES..=MAX_PAGE_BYTES).contains(&bytes)
                    && bytes <= limits.max_storage_buffer_binding_size
                    && bytes <= limits.max_buffer_size
            });
            if allowed {
                bytes
            } else {
                eprintln!(
                    "warning: {ENV_BRICK_PAGE_MIB}={text:?} is not a power-of-two MiB from {} to \
                     {} that this device can bind; ignored",
                    MIN_PAGE_BYTES / machine::MIB,
                    MAX_PAGE_BYTES / machine::MIB
                );
                None
            }
        }
        _ => {
            eprintln!(
                "warning: {ENV_BRICK_PAGE_MIB}={text:?} is not a power-of-two number of MiB; \
                 ignored"
            );
            None
        }
    }
}

/// The page cap that `BHAYANAK_BRICK_PAGES` asks for: a whole number from 1 up.
fn parse_pages_cap(text: &str) -> Option<usize> {
    match text.trim().parse::<usize>() {
        Ok(pages) if pages >= 1 => Some(pages),
        _ => {
            eprintln!("warning: {ENV_BRICK_PAGES}={text:?} is not a whole number from 1; ignored");
            None
        }
    }
}

/// The largest power of two number of words that fits in `bytes` bytes (at least 1).
fn largest_power_of_two_words(bytes: u64) -> usize {
    let words = (bytes / 4).min(usize::MAX as u64) as usize;
    if words == 0 {
        1
    } else {
        1usize << (usize::BITS - 1 - words.leading_zeros())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits_with(binding: u64, max_buffer: u64, storage_buffers: u32) -> wgpu::Limits {
        wgpu::Limits {
            max_storage_buffer_binding_size: binding,
            max_buffer_size: max_buffer,
            max_storage_buffers_per_shader_stage: storage_buffers,
            ..wgpu::Limits::default()
        }
    }

    fn big() -> Profile {
        Profile {
            threads: 16,
            memory: 32 * machine::GIB,
            video_memory: Some(24 * machine::GIB),
            ray_queries: true,
        }
    }

    #[test]
    fn a_big_device_gets_four_1_gib_pages_for_4_gib_and_room_for_growth() {
        // The 4090's wgpu limits: 2 GiB - 1 binding, 4 GiB - 2 MiB allocation size.
        let limits = limits_with(0x7fff_ffff, 4 * machine::GIB - 2 * machine::MIB, 48);
        let paging = ScenePaging::new(&big(), &limits);
        assert_eq!(paging.page_words, 1 << 28);
        assert_eq!(paging.page_shift, 28);
        assert_eq!(paging.page_bytes(), machine::GIB);
        assert_eq!(paging.pages, 4);
        // The profile budget is 4 GiB; the budget is the device cap less the growth room.
        let cap = profile_words(&big());
        assert_eq!(paging.bricks_words, cap);
        assert_eq!(paging.budget_words, cap - cap.div_ceil(5));
        assert!(paging.budget_words < cap);
    }

    #[test]
    fn the_low_end_gets_one_1_gib_page_and_room_for_the_rings_reserve() {
        // The GTX 1650 class: binding 2 GiB - 1. The page is 1 GiB, larger than the 512 MiB
        // budget, so the ring's reserved length (~2x use) has room before a buffer limit.
        let limits = limits_with(0x7fff_ffff, 4 * machine::GIB - 2 * machine::MIB, 48);
        let paging = ScenePaging::new(&Profile::LOW_END, &limits);
        assert_eq!(paging.page_bytes(), machine::GIB);
        assert_eq!(paging.pages, 1);
        assert_eq!(paging.bricks_words, machine::GIB as usize / 4);
        let cap = profile_words(&Profile::LOW_END);
        assert_eq!(paging.budget_words, cap - cap.div_ceil(5));
        assert!(paging.bricks_words >= 2 * paging.budget_words);
    }

    fn profile_words(profile: &Profile) -> usize {
        (profile.scene_budget() / 4) as usize
    }

    #[test]
    fn the_pages_have_a_floor_and_a_ceiling_and_cap_the_scene_at_the_devices_limits() {
        // The floor: a device that binds only 128 MiB needs 32 pages for the 4 GiB budget (its
        // room allows it), each page 128 MiB.
        let floor = ScenePaging::new(&big(), &limits_with(MIN_PAGE_BYTES, 4 * machine::GIB, 48));
        assert_eq!(floor.page_bytes(), MIN_PAGE_BYTES);
        assert_eq!(floor.pages, 32);
        assert_eq!(floor.bricks_words, profile_words(&big()));
        // The ceiling: a device that binds more than 1 GiB still gets pages of 1 GiB and needs
        // only the four the default budget is.
        let ceiling = ScenePaging::new(
            &big(),
            &limits_with(8 * machine::GIB, 16 * machine::GIB, 48),
        );
        assert_eq!(ceiling.page_bytes(), MAX_PAGE_BYTES);
        assert_eq!(ceiling.pages, 4);
    }

    #[test]
    fn an_arc_binding_limit_and_an_amd_buffer_limit_both_hold_4_gib() {
        // Intel Arc: wgpu binding limit 1 GiB - 4 -> 512 MiB pages; eight of them are 4 GiB.
        let arc = ScenePaging::new(&big(), &limits_with(1_073_741_820, 4_294_901_760, 48));
        assert_eq!(arc.page_bytes(), 512 * machine::MIB);
        assert_eq!(arc.pages, 8);
        assert_eq!(arc.bricks_words, profile_words(&big()));
        assert!(arc.budget_words < profile_words(&big()));

        // AMD: wgpu binding limit 2 GiB - 1 and allocation size 2 GiB. `max_buffer_size` is per
        // buffer, so four 1 GiB pages still give the whole 4 GiB.
        let amd = ScenePaging::new(&big(), &limits_with(0x7fff_ffff, 2 * machine::GIB, 48));
        assert_eq!(amd.page_bytes(), machine::GIB);
        assert_eq!(amd.pages, 4);
        assert_eq!(amd.bricks_words, profile_words(&big()));
        assert!(amd.budget_words < profile_words(&big()));
    }

    #[test]
    fn too_few_storage_bindings_use_fewer_pages_and_a_lower_cap() {
        // 9 existing storage buffers + 2 left = 2 pages of 1 GiB.
        let few = ScenePaging::new(&big(), &limits_with(0x7fff_ffff, 4 * machine::GIB, 11));
        assert_eq!(few.pages, 2);
        assert_eq!(few.bricks_words, 2 * machine::GIB as usize / 4);
        // Just one page left: a 1 GiB cap.
        let one = ScenePaging::new(&big(), &limits_with(0x7fff_ffff, 4 * machine::GIB, 10));
        assert_eq!(one.pages, 1);
        assert_eq!(one.bricks_words, machine::GIB as usize / 4);
        // None left: still the one page a shader cannot do without (the device's own shader was
        // already over its limit), and the cap follows the page.
        let none = ScenePaging::new(&big(), &limits_with(0x7fff_ffff, 4 * machine::GIB, 9));
        assert_eq!(none.pages, 1);
    }

    #[test]
    fn the_vram_caps_which_profile_gets_which_pages() {
        // A 4 GB card with hardware rays in an 8-thread PC: its VRAM budget is under the
        // 4 GiB ceiling, and the paging follows it.
        let card = Profile {
            threads: 8,
            memory: 16 * machine::GIB,
            video_memory: Some(4 * machine::GIB),
            ray_queries: true,
        };
        let limits = limits_with(0x7fff_ffff, 4 * machine::GIB - 2 * machine::MIB, 48);
        let paging = ScenePaging::new(&card, &limits);
        let expected = card.scene_budget();
        assert!(expected < machine::GIB);
        assert_eq!(paging.pages, 1);
        assert_eq!(paging.bricks_words, machine::GIB as usize / 4);
        let cap = (expected / 4) as usize;
        assert_eq!(paging.budget_words, cap - cap.div_ceil(5));
        // A card at the floor gets a 1 GiB address space and the 512 MiB budget.
        let tiny = Profile {
            video_memory: Some(512 * machine::MIB),
            ..card
        };
        assert_eq!(tiny.scene_budget(), machine::SCENE_FLOOR);
        let p = ScenePaging::new(&tiny, &limits);
        assert_eq!(p.pages, 1);
    }

    #[test]
    fn a_forced_tiny_page_layout_has_power_of_two_pages_and_no_straddle_space_outside_them() {
        let paging = ScenePaging::for_test(1024, 4);
        assert_eq!(paging.page_words, 1024);
        assert_eq!(paging.page_shift, 10);
        assert_eq!(paging.bricks_words, 4096);
        // Many pages are allowed now that the count is derived: up to the 2^31-word ceiling.
        let many = ScenePaging::for_test(1024, 1024);
        assert_eq!(many.pages, 1024);
        assert_eq!(many.bricks_words, 1024 * 1024);
    }

    #[test]
    fn the_page_count_cap_lowers_the_shaders_pages_and_the_budget_with_them() {
        let limits = limits_with(0x7fff_ffff, 4 * machine::GIB - 2 * machine::MIB, 48);
        for (text, pages) in [("1", 1), (" 2 ", 2), ("3", 3), ("4", 4), ("9", 4)] {
            let cap = parse_pages_cap(text);
            assert!(cap.is_some(), "{text:?}");
            let paging = ScenePaging::compute(&big(), &limits, None, cap);
            assert_eq!(paging.pages, pages, "{text:?}");
            assert_eq!(paging.bricks_words, pages as usize * paging.page_words);
            assert!(paging.budget_words < paging.bricks_words);
        }
        for text in ["0", "-1", "two", "1.5", ""] {
            assert_eq!(parse_pages_cap(text), None, "{text:?}");
        }
        // No cap leaves the default's four pages.
        assert_eq!(ScenePaging::compute(&big(), &limits, None, None).pages, 4);
    }

    #[test]
    fn the_shaders_pages_follow_the_scene_between_one_and_the_devices() {
        // Floor: no scene (0 pages made) or one page is a one-page shader on any device.
        let low = limits_with(256 * machine::MIB, 512 * machine::MIB, 16);
        let paging = ScenePaging::compute(&Profile::LOW_END, &low, None, None);
        assert!(paging.pages >= 1);
        assert_eq!(paging.shader_pages(0).pages, 1);
        assert_eq!(paging.shader_pages(1).pages, 1);
        // Ceiling: never more than the device's pages, which the bind group layout has.
        let big_limits = limits_with(0x7fff_ffff, 4 * machine::GIB - 2 * machine::MIB, 48);
        let paging = ScenePaging::compute(&big(), &big_limits, None, None);
        assert_eq!(paging.pages, 4);
        for (active, shaders) in [(0, 1), (1, 1), (2, 2), (4, 4), (9, 4)] {
            let pages = paging.shader_pages(active);
            assert_eq!(pages.pages, shaders, "{active} active pages");
            assert_eq!(pages.page_shift, paging.page_shift);
        }
    }

    #[test]
    fn the_page_override_takes_a_power_of_two_mib_the_device_can_bind() {
        let limits = limits_with(0x7fff_ffff, 4 * machine::GIB - 2 * machine::MIB, 48);
        for mib in [128, 256, 512, 1024] {
            let bytes = parse_page_override(&mib.to_string(), &limits);
            assert_eq!(bytes, Some(mib * machine::MIB), "{mib}");
            let paging = ScenePaging::compute(&big(), &limits, bytes, None);
            assert_eq!(paging.page_bytes(), mib * machine::MIB);
            assert_eq!(u64::from(paging.pages), 4096 / mib);
            assert_eq!(paging.bricks_words, profile_words(&big()));
        }
        for text in ["64", "2048", "300", "0", "-128", "lots", "128.0"] {
            assert_eq!(parse_page_override(text, &limits), None, "{text:?}");
        }
        // A page the device cannot bind is ignored.
        let small = limits_with(256 * machine::MIB, 4 * machine::GIB, 48);
        assert_eq!(parse_page_override("512", &small), None);
        assert_eq!(parse_page_override("256", &small), Some(256 * machine::MIB));
        let low_max = limits_with(0x7fff_ffff, 128 * machine::MIB, 48);
        assert_eq!(parse_page_override("256", &low_max), None);
        assert_eq!(
            parse_page_override("128", &low_max),
            Some(128 * machine::MIB)
        );
    }
}
