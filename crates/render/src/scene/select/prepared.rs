//! Trial (#564): a region's part of the tree worked out off the scene thread, and linked in on it.
//!
//! [`Selection::prepare`] only reads: for each parent whose children have arrived, which of them
//! are nodes, drawn, buried, waiting or queued, and which nodes beside them change.
//! [`Selection::link`] puts that into the tree. All the parents of one call are of one level, and
//! the store holds the whole step's bricks, so no verdict depends on the order of the parents.
//! Never merged.

use super::*;

/// A child of a parent that splits, as the node it is to be.
struct Child {
    coord: BrickCoord,
    draws: bool,
    want: bool,
    margin: bool,
    stuck: bool,
    /// How far the camera goes before it could change; none for a node nobody watches.
    slack: Option<f64>,
}

enum Verdict {
    /// Anything but a plain split: the scene thread does it the old way, if the parent is waiting
    /// for its children by then.
    Serial,
    Split {
        slack: f64,
        children: usize,
    },
}

/// The verdicts of a fixed piece of a step's parents, in their order.
#[derive(Default)]
pub struct Prepared {
    parents: Vec<(Key, Verdict)>,
    children: Vec<Child>,
    /// Nodes that were there before the step and that its bricks change.
    rechecks: Vec<Key>,
    /// The neighbours across the face of a load region of the new solid bricks on it: what a
    /// worker that ran beside the other regions' would have to have looked at again.
    border: Vec<Key>,
}

/// The counts of a linked step.
pub static LINKED: [std::sync::atomic::AtomicU64; 4] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// The time of a link's parts: the parents, the re-checks and the borders.
pub static LINK_NS: [std::sync::atomic::AtomicU64; 3] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 3];

fn timed(part: usize, began: &mut std::time::Instant) {
    let now = std::time::Instant::now();
    LINK_NS[part].fetch_add(
        (now - *began).as_nanos() as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
    *began = now;
}

impl Selection {
    /// What [`Selection::arrived`] would make of `parents`, without touching the tree.
    /// `region` is the edge of the load region in bricks of the children's level.
    pub(crate) fn prepare(&self, store: &BrickStore, parents: &[Key], region: i32) -> Prepared {
        let mut out = Prepared::default();
        for &key in parents {
            let (level, coord) = key;
            let below = level - 1;
            let mut verdict = Verdict::Serial;
            if self.waiting.contains(&key) && self.nodes.contains_key(&key) {
                if self.drawn_split(key, None)
                    && let Plan::Split(present) =
                        decide(store, level, coord, || probe(store, level, coord))
                {
                    let from = out.children.len();
                    let mut plain = true;
                    for (child, p) in present {
                        let ck = (below, child);
                        let want = match plan(store, self.bands, self.placed, ck, p) {
                            Plan::Whole => false,
                            Plan::Wait => true,
                            Plan::Split(_) => {
                                plain = false;
                                break;
                            }
                        };
                        let mut margin = false;
                        let mut margin_want = false;
                        if !self.reach.is_none() {
                            let reach = self.placed.distance(below, child);
                            margin = self.bands.split(below, reach, Some(false))
                                && self.placed.in_cap_wanted(below, child, false);
                            if margin {
                                if store.children_resident(below, child) {
                                    plain = false;
                                    break;
                                }
                                margin_want = true;
                            }
                        }
                        let stuck = self.drawn_split(ck, Some(false));
                        let slack = (!stuck)
                            .then(|| {
                                let distance = brick_distance(self.camera, below, child);
                                node_slack(self.bands, self.placed, ck, distance, false, margin)
                            })
                            .filter(|s| s.is_finite());
                        out.children.push(Child {
                            coord: child,
                            draws: p.draws,
                            want: want || margin_want,
                            margin,
                            stuck,
                            slack,
                        });
                        if p.solid {
                            for n in faces(child) {
                                let across = (0..3).any(|a| {
                                    n.0[a].div_euclid(region) != child.0[a].div_euclid(region)
                                });
                                if across {
                                    out.border.push((below, n));
                                }
                            }
                        }
                    }
                    if plain {
                        let distance = brick_distance(self.camera, level, coord);
                        verdict = Verdict::Split {
                            slack: node_slack(self.bands, self.placed, key, distance, true, false),
                            children: out.children.len() - from,
                        };
                    } else {
                        out.children.truncate(from);
                    }
                }
            }
            out.parents.push((key, verdict));
            // The nodes beside the children that were there before: only those that a re-check
            // would change are listed.
            for child in coord.children() {
                for n in faces(child).filter(|n| n.parent() != coord) {
                    let at = (below, n);
                    let Some(node) = self.nodes.get(&at) else {
                        continue;
                    };
                    if !store.is_full_known(below, n) {
                        continue;
                    }
                    let p = probe(store, below, n);
                    let changes = !p.present
                        || (node.state == State::Whole
                            && (node.draws != p.draws || self.recheck_may_change(store, at, node)));
                    if changes {
                        out.rechecks.push(at);
                    }
                }
            }
        }
        out
    }

    /// Whether a re-check of the whole node `at`, which is drawn as it should be, could change
    /// the tree. Saying yes to one that changes nothing only costs the scene thread its time.
    fn recheck_may_change(&self, store: &BrickStore, at: Key, node: &Node) -> bool {
        let (level, coord) = at;
        let distance = brick_distance(self.camera, level, coord);
        if !self.bands.split(level, distance, Some(false)) {
            return !watched(node.stamp);
        }
        if self.drawn_split(at, Some(false)) {
            return store.children_resident(level, coord)
                || !self.waiting.contains(&at)
                || (node.draws && !self.stuck.contains(&at))
                || watched(node.stamp);
        }
        if !watched(node.stamp) {
            return true;
        }
        if self.reach.is_none() {
            return false;
        }
        let reach = self.placed.distance(level, coord);
        let inside = self.bands.split(level, reach, Some(node.margin))
            && self.placed.in_cap_wanted(level, coord, node.margin);
        inside != node.margin
            || (inside && (store.children_resident(level, coord) || !self.waiting.contains(&at)))
    }

    /// Puts what [`Selection::prepare`] worked out into the tree, in the order of the pieces.
    pub(crate) fn link(&mut self, store: &BrickStore, pieces: Vec<Prepared>) -> Diff {
        use std::sync::atomic::Ordering::Relaxed;
        let mut diff = Diff::default();
        let mut rechecks = Vec::new();
        let mut began = std::time::Instant::now();
        for piece in &pieces {
            let mut children = piece.children.as_slice();
            for (key, verdict) in &piece.parents {
                let (key, level) = (*key, key.0);
                self.update_hole(store, key);
                let taken = match verdict {
                    Verdict::Split { children: n, .. } => {
                        let (taken, rest) = children.split_at(*n);
                        children = rest;
                        taken
                    }
                    _ => &[],
                };
                if !self.waiting.remove(&key) {
                    continue;
                }
                match verdict {
                    Verdict::Serial => {
                        LINKED[1].fetch_add(1, Relaxed);
                        self.revisit_whole_as(store, key, None, &mut diff);
                        if self
                            .nodes
                            .get(&key)
                            .is_none_or(|node| node.state == State::Whole)
                        {
                            self.want_below(store, self.placed, key);
                        }
                    }
                    // Evicted since the worker looked: the old way waits for it again.
                    Verdict::Split { .. } if !store.children_resident(level, key.1) => {
                        self.revisit_whole_as(store, key, None, &mut diff);
                        self.want_below(store, self.placed, key);
                    }
                    Verdict::Split { slack, .. } => {
                        if self.nodes.get(&key).is_some_and(|node| node.draws) {
                            self.undraw(level, key, &mut diff);
                        }
                        self.place_node(key, State::Split, false, false, Some(*slack));
                        for child in taken {
                            let ck = (level - 1, child.coord);
                            self.place_node(
                                ck,
                                State::Whole,
                                child.draws,
                                child.margin,
                                child.slack,
                            );
                            if child.want {
                                self.want(ck);
                            }
                            if child.draws {
                                self.drawn[level - 1] += 1;
                                diff.add(ck);
                                if child.stuck {
                                    self.add_stuck(ck);
                                }
                            }
                        }
                        LINKED[0].fetch_add(taken.len() as u64, Relaxed);
                    }
                }
            }
            rechecks.extend_from_slice(&piece.rechecks);
        }
        timed(0, &mut began);
        rechecks.sort_unstable();
        rechecks.dedup();
        LINKED[2].fetch_add(rechecks.len() as u64, Relaxed);
        for key in rechecks {
            self.recheck(store, key, &mut diff);
        }
        timed(1, &mut began);
        // The borders: a neighbour that has come in full since the worker looked would be a
        // re-check. Here the store had the whole step already, so this is the look alone.
        for piece in &pieces {
            LINKED[3].fetch_add(piece.border.len() as u64, Relaxed);
            for &(level, coord) in &piece.border {
                let full = store
                    .level(level)
                    .and_then(|l| l.brick(coord))
                    .is_some_and(brick_store::Brick::is_full);
                std::hint::black_box(full);
            }
        }
        timed(2, &mut began);
        diff
    }

    fn place_node(
        &mut self,
        key: Key,
        state: State,
        draws: bool,
        margin: bool,
        slack: Option<f64>,
    ) {
        let slack = slack.filter(|s| s.is_finite());
        let stamp = slack.map_or(0, |_| {
            self.stamps += 1;
            self.stamps
        });
        self.nodes.insert(
            key,
            Node {
                state,
                draws,
                margin,
                hole: false,
                stamp,
            },
        );
        if let Some(slack) = slack {
            self.watch(key, stamp, state == State::Split, margin, slack);
        }
    }

    /// What [`Selection::trial_hash`] hashes, a line each, sorted: to see where two trees differ.
    pub(crate) fn trial_lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .nodes
            .iter()
            .map(|(&(level, c), n)| {
                format!(
                    "node {level} {:?} split {} draws {} margin {} hole {} watched {}",
                    c.0,
                    n.state == State::Split,
                    n.draws,
                    n.margin,
                    n.hole,
                    watched(n.stamp)
                )
            })
            .collect();
        for (name, set) in [("waiting", &self.waiting), ("stuck", &self.stuck)] {
            lines.extend(set.iter().map(|&(l, c)| format!("{name} {l} {:?}", c.0)));
        }
        lines.sort_unstable();
        lines
    }

    /// What the tree says, whatever the order it was made in: every node, what waits, what is
    /// stuck and what is drawn.
    pub(crate) fn trial_hash(&self) -> (u64, usize) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        let mut nodes: Vec<(Key, bool, bool, bool, bool, bool)> = self
            .nodes
            .iter()
            .map(|(&k, n)| {
                let split = n.state == State::Split;
                (k, split, n.draws, n.margin, n.hole, watched(n.stamp))
            })
            .collect();
        nodes.sort_unstable();
        nodes.hash(&mut hash);
        for set in [&self.waiting, &self.stuck] {
            let mut keys: Vec<&Key> = set.iter().collect();
            keys.sort_unstable();
            keys.hash(&mut hash);
        }
        self.drawn.hash(&mut hash);
        (hash.finish(), nodes.len())
    }
}
