//! Reads the graphics card that the renderers draw with, for the machine's profile (#646).
//!
//! The memory is Vulkan's memory heaps, through wgpu-hal's raw adapter (`wgpu` itself gives no
//! figure): the total of each, not what is free now, so that the look does not change from one
//! start to the next. Vulkan is the only backend (ADR 0001); a DX12 one would read DXGI's
//! `DedicatedVideoMemory` here. What counts of the heaps is `machine::Card`'s business.

use std::time::Instant;

use ash::vk;

use crate::shared_instance;

/// The adapter that a renderer asks for: the headless ones with no surface, the window with its
/// own, which only takes away the adapters that cannot present to it.
pub(crate) fn adapter_options<'a, 'b>(
    surface: Option<&'a wgpu::Surface<'b>>,
) -> wgpu::RequestAdapterOptions<'a, 'b> {
    wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: surface,
        ..Default::default()
    }
}

/// Reads the card on a thread of its own, so that the start waits for it only where a budget needs
/// it (`machine::profile`). Call it before the profile is first read. It makes the one Vulkan
/// instance that the process's renderers then use, and asks for the adapter that they ask for, so
/// it is the card they draw with and not another of the machine's.
pub fn read_card() {
    let report = machine::expect_card();
    // A thread that cannot be made drops the report, which says "not known".
    let spawned = std::thread::Builder::new()
        .name("read card".to_string())
        .spawn(move || {
            let started = Instant::now();
            let adapter =
                pollster::block_on(shared_instance().request_adapter(&adapter_options(None)));
            let card = adapter.ok().map(|adapter| card_of(&adapter));
            let line = card
                .as_ref()
                .map_or("no adapter".to_string(), machine::Card::describe);
            report.report(card);
            eprintln!("card: {line}; read in {:.1?}", started.elapsed());
        });
    if let Err(why) = spawned {
        eprintln!("warning: the graphics card is not read ({why})");
    }
}

/// What `adapter` says of itself. An adapter that is not Vulkan's has no heaps.
fn card_of(adapter: &wgpu::Adapter) -> machine::Card {
    let info = adapter.get_info();
    let kind = match info.device_type {
        wgpu::DeviceType::DiscreteGpu => machine::CardKind::Discrete,
        wgpu::DeviceType::IntegratedGpu => machine::CardKind::Integrated,
        wgpu::DeviceType::Cpu => machine::CardKind::Software,
        wgpu::DeviceType::VirtualGpu | wgpu::DeviceType::Other => machine::CardKind::Other,
    };
    // SAFETY: the raw adapter is only read, while `adapter`, which it borrows from, is alive.
    let heaps = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }.map(|hal| {
        // SAFETY: the physical device is one of this instance's, and the call only reads it.
        let memory = unsafe {
            hal.shared_instance()
                .raw_instance()
                .get_physical_device_memory_properties(hal.raw_physical_device())
        };
        memory
            .memory_heaps_as_slice()
            .iter()
            .map(|heap| machine::Heap {
                bytes: heap.size,
                device_local: heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL),
            })
            .collect()
    });
    machine::Card {
        name: info.name,
        kind,
        heaps: heaps.unwrap_or_default(),
    }
}

/// Says so if a renderer's adapter is not the card that the budgets were worked out for: a window
/// can only be presented to by some adapters, which the read before the window cannot know.
pub(crate) fn warn_if_another(adapter: &wgpu::Adapter) {
    let name = adapter.get_info().name;
    if let Some(card) = machine::card()
        && card.name != name
    {
        eprintln!(
            "warning: the game draws with {name}, but the machine's budgets were worked out for {}",
            card.name
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a Vulkan driver; CI uses lavapipe, which is a software renderer.
    #[test]
    fn the_adapters_heaps_are_read_and_a_software_one_is_not_known() {
        let adapter =
            pollster::block_on(shared_instance().request_adapter(&adapter_options(None))).unwrap();
        let card = card_of(&adapter);
        assert!(card.heaps.iter().any(|h| h.bytes > 0 && h.device_local));
        if card.kind != machine::CardKind::Discrete {
            assert_eq!(card.video_memory(), None, "{card:?}");
        }
    }
}
