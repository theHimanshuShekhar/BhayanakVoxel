//! Brick-level connectivity: the joined pieces inside each brick are found once, and the search
//! then walks pieces, not Voxels. An Edit re-labels only the bricks that it changed.

use crate::grid::*;
use crate::search::*;
use brick_store::VoxelMask;

#[derive(Clone)]
pub struct Piece {
    pub voxels: u32,
    pub ground: bool,
    pub mask: VoxelMask,
}

/// The joined pieces of one brick, lowest Voxel first.
pub fn label(coord: [i32; 3], mask: &VoxelMask, rules: Rules) -> Vec<Piece> {
    let ground = ground_mask(coord, mask, rules);
    let mut left = *mask;
    let mut out = Vec::new();
    while any(&left) {
        let mut one = EMPTY;
        set(&mut one, bits(&left).next().expect("a bit"));
        let part = close(&one, mask, rules.conn);
        for z in 0..8 {
            left[z] &= !part[z];
        }
        out.push(Piece {
            voxels: count(&part) as u32,
            ground: (0..8).any(|z| part[z] & ground[z] != 0),
            mask: part,
        });
    }
    out
}

pub struct Graph {
    pub coords: Vec<[i32; 3]>,
    pub index: FastMap<[i32; 3], u32>,
    /// The first piece of each brick, and one more for the end.
    pub first: Vec<u32>,
    pub pieces: Vec<Piece>,
    pub edge_start: Vec<u32>,
    pub edges: Vec<u32>,
    pub brick_of: Vec<u32>,
}

impl Graph {
    pub fn build(masks: &Masks, rules: Rules, threads: usize) -> Graph {
        let coords = masks.sorted_coords();
        let labels = machine::par_map(&coords, 32, threads, |c| label(*c, &masks.0[c], rules));
        let mut index: FastMap<[i32; 3], u32> = FastMap::default();
        let mut first = vec![0u32];
        let mut pieces = Vec::new();
        let mut brick_of = Vec::new();
        for (b, (c, l)) in coords.iter().zip(labels).enumerate() {
            index.insert(*c, b as u32);
            brick_of.extend(std::iter::repeat_n(b as u32, l.len()));
            pieces.extend(l);
            first.push(pieces.len() as u32);
        }
        let numbers: Vec<u32> = (0..coords.len() as u32).collect();
        let links = machine::par_map(&numbers, 32, threads, |&b| {
            let c = coords[b as usize];
            let own = first[b as usize]..first[b as usize + 1];
            let mut out: Vec<Vec<u32>> = vec![Vec::new(); own.len()];
            for &d in directions(rules.conn) {
                let Some(&n) = index.get(&step(c, d)) else {
                    continue;
                };
                for (k, p) in own.clone().enumerate() {
                    let over = spill(&pieces[p as usize].mask, d, rules.conn);
                    if !any(&over) {
                        continue;
                    }
                    for q in first[n as usize]..first[n as usize + 1] {
                        let other = &pieces[q as usize].mask;
                        if (0..8).any(|z| over[z] & other[z] != 0) {
                            out[k].push(q);
                        }
                    }
                }
            }
            out
        });
        let mut edge_start = vec![0u32];
        let mut edges = Vec::new();
        for l in links.into_iter().flatten() {
            edges.extend(l);
            edge_start.push(edges.len() as u32);
        }
        Graph {
            coords,
            index,
            first,
            pieces,
            edge_start,
            edges,
            brick_of,
        }
    }

    /// Bytes held: what a server would keep to do this.
    pub fn bytes(&self) -> usize {
        self.coords.len() * (12 + 16 + 4)
            + self.pieces.len() * (std::mem::size_of::<Piece>() + 8)
            + self.edges.len() * 4
    }

    /// The pieces that hold Voxels of `seeds`.
    pub fn pieces_at(&self, seeds: &[([i32; 3], VoxelMask)]) -> Vec<u32> {
        let mut out = Vec::new();
        for (c, m) in seeds {
            if let Some(&b) = self.index.get(c) {
                for p in self.first[b as usize]..self.first[b as usize + 1] {
                    if (0..8).any(|z| self.pieces[p as usize].mask[z] & m[z] != 0) {
                        out.push(p);
                    }
                }
            }
        }
        out
    }

    /// For each start piece not already covered: walk the graph until the ground or the end.
    pub fn search(&self, starts: &[u32]) -> Found {
        let mut mark = vec![0u32; self.pieces.len()];
        let mut fates = vec![Fate::Loose];
        let mut components = Vec::new();
        let mut visited = 0;
        let mut touched = vec![false; self.coords.len()];
        for &start in starts {
            if mark[start as usize] != 0 {
                continue;
            }
            let id = fates.len() as u32;
            let mut stack = vec![start];
            mark[start as usize] = id;
            let mut seen = Vec::new();
            let mut voxels = 0;
            let mut fate = Fate::Loose;
            while let Some(p) = stack.pop() {
                let piece = &self.pieces[p as usize];
                seen.push(p);
                voxels += u64::from(piece.voxels);
                touched[self.brick_of[p as usize] as usize] = true;
                if piece.ground {
                    fate = Fate::Held;
                    break;
                }
                let links =
                    self.edge_start[p as usize] as usize..self.edge_start[p as usize + 1] as usize;
                let mut met_held = false;
                // Pushed lowest brick last, so that the walk goes down first.
                let mut next: Vec<u32> = self.edges[links].to_vec();
                next.sort_by_key(|&q| {
                    let c = self.coords[self.brick_of[q as usize] as usize];
                    std::cmp::Reverse(c.iter().map(|&v| i64::from(v) * i64::from(v)).sum::<i64>())
                });
                for q in next {
                    let m = mark[q as usize];
                    if m == 0 {
                        mark[q as usize] = id;
                        stack.push(q);
                    } else if m != id && fates[m as usize] == Fate::Held {
                        met_held = true;
                    }
                }
                if met_held {
                    fate = Fate::Held;
                    break;
                }
            }
            fates.push(fate);
            visited += voxels;
            let mut bricks: Vec<([i32; 3], VoxelMask)> = Vec::new();
            if fate == Fate::Loose {
                seen.sort_unstable();
                for p in seen {
                    let c = self.coords[self.brick_of[p as usize] as usize];
                    let m = self.pieces[p as usize].mask;
                    match bricks.last_mut() {
                        Some(last) if last.0 == c => {
                            for z in 0..8 {
                                last.1[z] |= m[z];
                            }
                        }
                        _ => bricks.push((c, m)),
                    }
                }
            }
            components.push(Component {
                voxels,
                fate,
                bricks,
            });
        }
        Found {
            visited,
            bricks: touched.iter().filter(|&&t| t).count(),
            components,
        }
    }
}
