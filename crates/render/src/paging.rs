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
//! * a page is a power of two number of words, at most [`MAX_PAGE_BYTES`] (1 GiB), the profile's
//!   scene budget, the device's `max_storage_buffer_binding_size` and its `max_buffer_size`, and at
//!   least [`MIN_PAGE_BYTES`] (128 MiB) where the device allows it;
//! * up to [`MAX_PAGES`] (4) pages are bound as plain separate storage buffers (bindings 4 to 7),
//!   capped by the storage bindings the shaders have left in `max_storage_buffers_per_shader_stage`;
//! * `4 GiB` of the default profile's budget takes 4 pages of 1 GiB, the low end's 512 MiB takes
//!   one page of 512 MiB, and a device whose binding limit is 1 GiB - 4 gets 512 MiB pages and a
//!   2 GiB cap;
//! * the scene's in-use budget is the smaller of the profile's budget ([`machine::Profile::scene_budget`]),
//!   `page size * pages` and `max_buffer_size`, less the spare room growth needs: a buffer that
//!   fills grows by a quarter of its length, so the budget reserves a fifth of the device cap for
//!   that growth and the coarsening keeps every page's offsets inside the bound.
//!
//! The shaders pick a page from the high bits of the brick's word offset and the rest is the word's
//! index in the page. The scene's CPU packer lays bricks out so that no brick crosses a page
//! boundary; its layout is padded at [`DEFAULT_PAGE_WORDS`] (128 MiB) so every page layout at or
//! above the floor is aligned with it. A test can force a tiny page layout through
//! [`ScenePaging::for_test`] to exercise several pages on a small scene.

use machine::Profile;

/// The ceiling on one brick page: 1 GiB, from #438 and the hardware research of 2026-12-16.
pub const MAX_PAGE_BYTES: u64 = machine::GIB;
/// The floor on one brick page: 128 MiB, the smallest `maxStorageBufferRange` common drivers report
/// (older Intel drivers).
pub const MIN_PAGE_BYTES: u64 = 128 * machine::MIB;
/// The most separate page bindings: four pages of 1 GiB are the default profile's 4 GiB.
pub const MAX_PAGES: u32 = 4;
/// Storage buffers the heaviest shader binds besides the brick pages: table, regions, brick refs
/// (group 0), the Material table, sky CDF, emitters and the radiance cache (group 1), and the
/// hardware backend's instances and box pool (group 2).
pub const OTHER_STORAGE_BINDINGS: u32 = 9;
/// The word layout the CPU scene packer pads at by default: 128 MiB in bytes.
pub const DEFAULT_PAGE_WORDS: usize = (MIN_PAGE_BYTES / 4) as usize;

/// The device's brick page layout and the scene budget that fits it (#438).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScenePaging {
    /// Words in one page; a power of two.
    pub page_words: usize,
    /// log2 of `page_words`, the shift that picks the page from a brick word offset.
    pub page_shift: u32,
    /// How many pages the shaders declare and bind, 1 to [`MAX_PAGES`].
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
        // A page is at most 1 GiB, the device's binding range and its allocation size, and a power
        // of two words so the shader's page is the word offset's high bits.
        let page_bytes = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size)
            .min(MAX_PAGE_BYTES)
            .min(profile.scene_budget().max(MIN_PAGE_BYTES));
        let page_words = largest_power_of_two_words(page_bytes).max(1);
        let page_shift = page_words.trailing_zeros();
        let single_buffer_words = (limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size)
            / 4) as usize;
        let bind_room = limits
            .max_storage_buffers_per_shader_stage
            .saturating_sub(OTHER_STORAGE_BINDINGS)
            .clamp(1, MAX_PAGES);
        let profile_words = (profile.scene_budget() / 4) as usize;
        let max_buffer_words = (limits.max_buffer_size / 4) as usize;
        // The device cap before growth room: the profile's budget, capped by the pages the device
        // can bind and by the device's allocation limit.
        let cap_words = profile_words
            .min(page_words.saturating_mul(bind_room as usize))
            .min(max_buffer_words);
        let pages = cap_words.div_ceil(page_words).clamp(1, bind_room as usize) as u32;
        let bricks_words = page_words.saturating_mul(pages as usize);
        let device_cap_words = profile_words.min(bricks_words).min(max_buffer_words);
        // Growth adds a quarter of a buffer; reserve a fifth of the cap for it.
        let spare_words = device_cap_words.div_ceil(5);
        let budget_words = device_cap_words.saturating_sub(spare_words).max(1);
        Self {
            page_words,
            page_shift,
            pages,
            single_buffer_words,
            bricks_words,
            budget_words,
        }
    }

    /// A forced layout for a test of paging: `page_words` is a power of two, at least 1024 words
    /// (4 KiB, larger than the longest brick record); `pages` is 1 to [`MAX_PAGES`]. The budget is
    /// the whole addressable bricks space minus growth room.
    pub fn for_test(page_words: usize, pages: u32) -> Self {
        assert!(
            page_words.is_power_of_two(),
            "{page_words} is not a power of two"
        );
        assert!(
            page_words >= 1024,
            "a page must hold the longest brick record"
        );
        assert!((1..=MAX_PAGES).contains(&pages), "{pages} pages");
        let bricks_words = page_words * pages as usize;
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

    /// The mask of a word's index in its page.
    pub fn page_mask(&self) -> u32 {
        (self.page_words - 1) as u32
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
        let limits = limits_with(0x7fff_ffff, 4 * machine::GIB - 2 * machine::MIB, 16);
        let paging = ScenePaging::new(&big(), &limits);
        assert_eq!(paging.page_words, 1 << 28);
        assert_eq!(paging.page_shift, 28);
        assert_eq!(paging.page_bytes(), machine::GIB);
        assert_eq!(paging.pages, 4);
        // The profile budget is 4 GiB; the cap is the smaller allocation size, less the growth
        // room, and fits in the 4 pages.
        let cap = ((4 * machine::GIB - 2 * machine::MIB) / 4) as usize;
        assert_eq!(paging.budget_words, cap - cap.div_ceil(5));
        assert!(paging.bricks_words >= cap);
        assert!(paging.budget_words < cap);
    }

    #[test]
    fn the_low_end_gets_one_page_and_512_mib_capped() {
        let limits = limits_with(0x7fff_ffff, 4 * machine::GIB - 2 * machine::MIB, 16);
        let paging = ScenePaging::new(&Profile::LOW_END, &limits);
        assert_eq!(paging.page_bytes(), 512 * machine::MIB);
        assert_eq!(paging.pages, 1);
        let cap = (512 * machine::MIB / 4) as usize;
        assert_eq!(paging.budget_words, cap - cap.div_ceil(5));
        assert!(paging.bricks_words >= cap);
    }

    #[test]
    fn the_pages_have_a_floor_and_a_ceiling_and_cap_the_scene_at_the_devices_limits() {
        // The floor: a device that binds only 128 MiB.
        let floor = ScenePaging::new(&big(), &limits_with(MIN_PAGE_BYTES, 4 * machine::GIB, 16));
        assert_eq!(floor.page_bytes(), MIN_PAGE_BYTES);
        assert_eq!(floor.pages, 4);
        // 4 pages of 128 MiB cap the scene at 512 MiB, much below the profile's 4 GiB.
        assert_eq!(floor.bricks_words, 512 * machine::MIB as usize / 4);
        assert_eq!(
            floor.budget_words,
            floor.bricks_words - floor.bricks_words.div_ceil(5)
        );
        // The ceiling: a device that binds more than 1 GiB still gets pages of 1 GiB.
        let ceiling = ScenePaging::new(
            &big(),
            &limits_with(8 * machine::GIB, 16 * machine::GIB, 16),
        );
        assert_eq!(ceiling.page_bytes(), MAX_PAGE_BYTES);
        // Four 1 GiB pages are all the default profile's 4 GiB needs.
        assert_eq!(ceiling.pages, 4);
    }

    #[test]
    fn an_arc_binding_limit_and_an_amd_buffer_limit_both_lower_the_cap() {
        // Intel Arc: wgpu binding limit 1 GiB - 4 -> the largest power of two words is 512 MiB.
        // Four pages give 2 GiB, below the 4 GiB profile budget.
        let arc = ScenePaging::new(&big(), &limits_with(1_073_741_820, 4_294_901_760, 16));
        assert_eq!(arc.page_bytes(), 512 * machine::MIB);
        assert_eq!(arc.pages, 4);
        assert_eq!(arc.bricks_words, 2 * machine::GIB as usize / 4);
        assert!(arc.budget_words < 4 * machine::GIB as usize / 4);

        // AMD: wgpu binding limit 2 GiB - 1 and allocation size 2 GiB.
        let amd = ScenePaging::new(&big(), &limits_with(0x7fff_ffff, 2 * machine::GIB, 16));
        assert_eq!(amd.page_bytes(), machine::GIB);
        assert_eq!(amd.pages, 2);
        assert_eq!(amd.bricks_words, 2 * machine::GIB as usize / 4);
        assert!(amd.budget_words < 4 * machine::GIB as usize / 4);
    }

    #[test]
    fn too_few_storage_bindings_use_fewer_pages_and_a_lower_cap() {
        // 9 existing storage buffers + 2 left = 2 pages.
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
    fn a_forced_tiny_page_layout_has_power_of_two_pages_and_no_straddle_space_outside_them() {
        let paging = ScenePaging::for_test(1024, 4);
        assert_eq!(paging.page_words, 1024);
        assert_eq!(paging.page_shift, 10);
        assert_eq!(paging.page_mask(), 1023);
        assert_eq!(paging.bricks_words, 4096);
    }
}
