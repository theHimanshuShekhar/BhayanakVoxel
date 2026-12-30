//! Decoding allocates nothing, whatever it is given (#182). Alone in its own test binary: it
//! counts every allocation of the thread.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use net::{ClientMessage, ServerMessage, Wire, decode_hello, decode_journal_entry};

thread_local! {
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

struct Counting;

// SAFETY: every call is passed on to the system's allocator as it is.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
        // SAFETY: the caller's `layout` is passed on unchanged.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System` in `alloc`, with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn neither_encoding_nor_decoding_allocates() {
    // SplitMix64, as in the other tests.
    let mut state = 3_u64;
    let mut next = move || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    };
    let mut bytes = [0_u8; 100];
    let before = ALLOCATIONS.with(Cell::get);
    let mut taken = 0;
    for _ in 0..100_000 {
        for byte in &mut bytes {
            // Small values, so that many of the tags and enums are ones that there are.
            *byte = (next() % 4) as u8;
        }
        let len = (next() % bytes.len() as u64) as usize;
        bytes[0] = [0x01, 0x02, 0x03, 0x81, 0x82, 0x83, 0x84][(next() % 7) as usize];
        let input = &bytes[..len];
        if let Ok(message) = ClientMessage::decode(input) {
            taken += u32::from(message.encode().len() == len);
        }
        if let Ok(message) = ServerMessage::decode(input) {
            taken += u32::from(message.encode().len() == len);
        }
        let _ = decode_hello(input);
        let _ = decode_journal_entry(input);
    }
    assert_eq!(ALLOCATIONS.with(Cell::get), before);
    assert!(taken > 100, "nothing decoded: {taken}");
}
