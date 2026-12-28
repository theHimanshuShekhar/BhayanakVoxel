//! The low-end and default process-RAM breakdown (#439): what the **sampled** resident peak
//! (`resident_peak_mib`, at the step in `resident_peak_in`) is made of, part by part, so that a
//! budget can be held to its share of the machine. It is not a snapshot of the OS's
//! `whole_process_peak_mib`, which may have been reached before this run (or by an earlier one).

use planet_gen::world_map::MapMemory;
use serde::Serialize;

use crate::world::World;

/// One megabyte of MiB arithmetic.
const MIB: f64 = 1024.0 * 1024.0;

/// What a process's resident memory was made of at the sample: the parts hold the memory of the
/// structures this project owns, and [`MemoryBreakdown::allocator_mib`] is what is left of the
/// resident set (the allocator's held pages, the code and runtime, the driver and GPU host
/// mappings).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MemoryBreakdown {
    /// The client's brick store (its hash tables plus the heap of its mixed bricks).
    pub brick_store_mib: f64,
    /// The store's hash tables: the bricks' records, the coarse levels' `solid_below`, the water
    /// entries and the resident units.
    pub brick_store_index_mib: f64,
    /// The heap of the store's mixed bricks (`Box<Mixed>`, palettes, packed indices).
    pub brick_store_bricks_mib: f64,
    /// The trees' (Plants') site cache.
    pub sites_trees_mib: f64,
    /// The ground cover's site cache.
    pub sites_cover_mib: f64,
    /// The World map's texels.
    pub world_map_mib: f64,
    /// The map's derived wet/river bitmasks (its in-memory cache).
    pub world_map_cache_mib: f64,
    /// The loader's queue and tables now.
    pub loader_memory_mib: f64,
    /// The loader's job queue's allocated capacity now.
    pub loader_queue_mib: f64,
    /// The most jobs the loader has queued at once, and what `job_bytes` each took.
    pub loader_queue_peak_jobs: u64,
    pub loader_job_bytes: u64,
    pub loader_queue_peak_mib: f64,
    /// The loader's requested-brick table.
    pub loader_requested_mib: f64,
    /// The frame thread's copy of the scene's packed buffers.
    pub scene_host_mib: f64,
    /// The peak of the frame thread's copy while a buffer grew (the old and new words both).
    pub scene_host_peak_growth_mib: f64,
    /// The scene thread's scene: its packed buffers and its selection.
    pub scene_thread_mib: f64,
    pub scene_thread_buffers_mib: f64,
    pub scene_selection_mib: f64,
    /// The GPU upload staging belt's chunks (host-visible or device memory).
    pub upload_staging_mib: f64,
    /// The sum of the listed parts.
    pub parts_total_mib: f64,
    /// Resident peak minus the listed parts: what the allocator, runtime, driver and the rest hold.
    pub allocator_mib: f64,
}

impl MemoryBreakdown {
    /// Measures the breakdown of `world` (its store, scene thread's stats, loader's stats and
    /// selection), the world `map`, the upload `staging_bytes` and the process's `resident_peak`
    /// (`None` where the system does not say).
    pub fn measure(
        world: &World,
        map: MapMemory,
        staging_bytes: u64,
        resident_peak: Option<u64>,
        scene_host_peak_growth_bytes: u64,
    ) -> Self {
        let store = world.store().memory_bytes();
        let slow = &world.stats().slow;
        let sites = slow.site_memory;
        let scene_host = world.scene().memory_bytes();
        let scene_thread = slow.scene_memory;
        let loader = slow.loader_memory;
        let mib = |bytes: u64| bytes as f64 / MIB;
        let parts_total = store.total() as f64
            + sites.trees as f64
            + sites.cover as f64
            + sites.giants as f64
            + sites.middle as f64
            + map.total() as f64
            + loader.total_bytes as f64
            + scene_host.total() as f64
            + scene_thread.total() as f64
            + staging_bytes as f64;
        let parts_total_mib = parts_total / MIB;
        let allocator_mib = resident_peak
            .map(|resident| mib(resident) - parts_total_mib)
            .unwrap_or(0.0)
            .max(0.0);
        Self {
            brick_store_mib: mib(store.total()),
            brick_store_index_mib: mib(store.index),
            brick_store_bricks_mib: mib(store.bricks),
            // The giants' cache (#528) is counted with the trees'.
            sites_trees_mib: mib(sites.trees + sites.middle + sites.giants),
            sites_cover_mib: mib(sites.cover),
            world_map_mib: mib(map.texels),
            world_map_cache_mib: mib(map.cache),
            loader_memory_mib: mib(loader.total_bytes),
            loader_queue_mib: mib(loader.queue_bytes),
            loader_queue_peak_jobs: loader.queue_peak_jobs as u64,
            loader_job_bytes: loader.job_bytes,
            loader_queue_peak_mib: mib(loader.queue_peak_bytes),
            loader_requested_mib: mib(loader.requested_bytes),
            scene_host_mib: mib(scene_host.buffers),
            scene_host_peak_growth_mib: mib(scene_host_peak_growth_bytes),
            scene_thread_mib: mib(scene_thread.total()),
            scene_thread_buffers_mib: mib(scene_thread.buffers),
            scene_selection_mib: mib(scene_thread.selection),
            upload_staging_mib: mib(staging_bytes),
            parts_total_mib,
            allocator_mib,
        }
    }
}
