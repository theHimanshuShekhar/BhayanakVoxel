//! The tiles asked for and not yet handed out: each is made once, however often it was asked
//! for, and not at all once nobody wants it. No GPU in it.

use std::collections::{HashMap, VecDeque};
use std::sync::Weak;
use std::sync::mpsc::Sender;

use planet_gen::heights::{TileHeights, TileKey};

/// Where one ask's tiles go.
#[derive(Clone)]
pub(super) struct Waiter {
    pub to: Sender<(TileKey, TileHeights)>,
    /// Dead once the ask has been dropped.
    pub wanted: Weak<()>,
}

struct Entry {
    waiters: Vec<Waiter>,
    /// Being made.
    taken: bool,
    /// Which of the key's places in the order counts.
    place: u64,
}

#[derive(Default)]
pub(super) struct Queue {
    tiles: HashMap<TileKey, Entry>,
    /// The order to make them in, the most urgent first, each key with its place's number. A
    /// place left behind (the key moved, was taken or is gone) is passed over.
    order: VecDeque<(TileKey, u64)>,
    places: u64,
    untaken: usize,
}

impl Queue {
    /// Tiles not yet being made; some of them may no longer be wanted.
    pub fn waiting(&self) -> usize {
        self.untaken
    }

    /// Adds an ask of `keys`, the most urgent first: after what waits, or with `first` before it.
    pub fn ask(&mut self, keys: &[TileKey], waiter: &Waiter, first: bool) {
        // Backwards to the front keeps the order of the keys.
        for n in 0..keys.len() {
            let key = keys[if first { keys.len() - 1 - n } else { n }];
            let mut new = false;
            let entry = self.tiles.entry(key).or_insert_with(|| {
                new = true;
                Entry {
                    waiters: Vec::new(),
                    taken: false,
                    place: 0,
                }
            });
            entry.waiters.push(waiter.clone());
            self.untaken += usize::from(new);
            if new || (first && !entry.taken) {
                self.places += 1;
                entry.place = self.places;
                if first {
                    self.order.push_front((key, entry.place));
                } else {
                    self.order.push_back((key, entry.place));
                }
            }
        }
    }

    /// The most urgent tile that someone wants, which is then being made.
    pub fn take(&mut self) -> Option<TileKey> {
        while let Some((key, place)) = self.order.pop_front() {
            if self.claim(key, place) {
                return Some(key);
            }
        }
        None
    }

    /// The least urgent one.
    #[cfg_attr(not(test), expect(dead_code, reason = "for the CPU helpers"))]
    pub fn take_last(&mut self) -> Option<TileKey> {
        while let Some((key, place)) = self.order.pop_back() {
            if self.claim(key, place) {
                return Some(key);
            }
        }
        None
    }

    fn claim(&mut self, key: TileKey, place: u64) -> bool {
        let found = self.tiles.get_mut(&key);
        let Some(entry) = found.filter(|e| !e.taken && e.place == place) else {
            return false;
        };
        self.untaken -= 1;
        if entry.waiters.iter().all(|w| w.wanted.strong_count() == 0) {
            self.tiles.remove(&key);
            return false;
        }
        entry.taken = true;
        true
    }

    /// `keys` were taken and not made: they are next again, in their order.
    pub fn put_back(&mut self, keys: &[TileKey]) {
        for &key in keys.iter().rev() {
            if let Some(entry) = self.tiles.get_mut(&key).filter(|e| e.taken) {
                entry.taken = false;
                self.untaken += 1;
                self.places += 1;
                entry.place = self.places;
                self.order.push_front((key, entry.place));
            }
        }
    }

    /// Hands `tile` to everyone who asked for `key`.
    pub fn finish(&mut self, key: TileKey, tile: TileHeights) {
        let Some(mut entry) = self.tiles.remove(&key) else {
            return;
        };
        self.untaken -= usize::from(!entry.taken);
        let last = entry.waiters.pop();
        for waiter in &entry.waiters {
            // Whoever asked may no longer be waiting.
            let _ = waiter.to.send((key, tile.clone()));
        }
        if let Some(waiter) = last {
            let _ = waiter.to.send((key, tile));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::mpsc;

    use super::*;

    fn key(n: i32) -> TileKey {
        TileKey {
            face: 0,
            level: 0,
            at: [n, 0],
        }
    }

    fn tile(n: i32) -> TileHeights {
        TileHeights {
            ground: vec![n],
            ice: vec![n],
        }
    }

    type Ask = (Arc<()>, Waiter, mpsc::Receiver<(TileKey, TileHeights)>);

    fn ask() -> Ask {
        let (to, tiles) = mpsc::channel();
        let held = Arc::new(());
        let wanted = Arc::downgrade(&held);
        (held, Waiter { to, wanted }, tiles)
    }

    fn all(queue: &mut Queue) -> Vec<i32> {
        std::iter::from_fn(|| queue.take().map(|k| k.at[0])).collect()
    }

    #[test]
    fn a_tile_asked_for_twice_is_made_once_and_goes_to_both() {
        let mut queue = Queue::default();
        let ((_a, one, first), (_b, two, second)) = (ask(), ask());
        queue.ask(&[key(1), key(2)], &one, false);
        assert_eq!(queue.take(), Some(key(1)));
        // One is being made, one still waits.
        queue.ask(&[key(1), key(2), key(2)], &two, false);
        assert_eq!(queue.waiting(), 1);
        assert_eq!(all(&mut queue), [2]);
        queue.finish(key(1), tile(1));
        queue.finish(key(2), tile(2));
        assert_eq!(first.try_iter().count(), 2);
        let got: Vec<i32> = second.try_iter().map(|(k, _)| k.at[0]).collect();
        assert_eq!(got, [1, 2, 2]);
        assert_eq!(queue.waiting(), 0);
    }

    #[test]
    fn a_dropped_ask_is_not_made() {
        let mut queue = Queue::default();
        let ((gone, one, _first), (_b, two, second)) = (ask(), ask());
        queue.ask(&[key(1), key(2)], &one, false);
        queue.ask(&[key(2), key(3)], &two, false);
        drop(gone);
        assert_eq!(all(&mut queue), [2, 3]);
        assert_eq!(queue.waiting(), 0);
        queue.finish(key(2), tile(2));
        assert_eq!(second.try_iter().count(), 1);
    }

    #[test]
    fn urgent_asks_and_tiles_put_back_go_first() {
        let mut queue = Queue::default();
        let (_a, one, _tiles) = ask();
        queue.ask(&[key(1), key(2), key(3)], &one, false);
        queue.ask(&[key(4), key(3)], &one, true);
        assert_eq!(queue.waiting(), 4);
        assert_eq!(queue.take_last(), Some(key(2)));
        assert_eq!(queue.take(), Some(key(4)));
        assert_eq!(queue.take(), Some(key(3)));
        queue.put_back(&[key(4), key(3), key(2)]);
        assert_eq!(all(&mut queue), [4, 3, 2, 1]);
    }
}
