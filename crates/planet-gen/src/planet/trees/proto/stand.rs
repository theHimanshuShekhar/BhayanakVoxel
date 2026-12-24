//! #502 part 2: a stand of one prototype kind on the real ground, in place of the game's own
//! trees, for a forest frame in the game's light (`client lookdev`). A prototype, not to be
//! merged: it keeps no cache, asks every tree of every brick, and draws each kind in the game's
//! nearest Materials, not its own colours.

// A prototype that is never merged, so the platform's maths is fine here.
#![allow(clippy::disallowed_methods)]

use super::*;

/// The nearest of the game's Materials for a kind's bark and leaves.
fn game_materials(kind: usize) -> (&'static str, &'static str) {
    match FORMS[kind].plan {
        Plan::Whorled => ("bark", "conifer needles"),
        Plan::Umbrella => ("bark", "savanna leaves"),
        Plan::Palm => ("bark", "jungle leaves"),
        Plan::Leafy => ("bark", "leaves"),
    }
}

impl Planet {
    /// This Planet with a stand of `kind` (forest spacing) within `radius` metres of the point at
    /// `lat`, `lon` degrees, and no other trees; the few metres round the point are left open.
    pub fn with_proto_stand(mut self, lat: f64, lon: f64, kind: usize, radius: f64) -> Planet {
        let table = materials::MaterialTable::built_in();
        let (bark, leaf) = game_materials(kind);
        let id = |name: &str| Material(table.by_name(name).expect("a built in Material").id);
        let (bark, leaf) = (id(bark), id(leaf));
        let (lat, lon) = (lat.to_radians(), lon.to_radians());
        let up = [lat.cos() * lon.cos(), lat.sin(), lat.cos() * lon.sin()];
        let east = unit([-up[2], 0.0, up[0]]).unwrap_or([1.0, 0.0, 0.0]);
        let north = [
            up[1] * east[2] - up[2] * east[1],
            up[2] * east[0] - up[0] * east[2],
            up[0] * east[1] - up[1] * east[0],
        ];
        // Forest spacing: a little under the forest crown's width.
        let spacing = 0.8 * FORMS[kind].width.1;
        let n = (radius / spacing).ceil() as i32;
        let mut sites = Vec::new();
        for i in -n..=n {
            for j in -n..=n {
                let h = crate::hash(502, [i, j, kind as i32]);
                let part = |shift: u32| ((h >> shift) & 0xffff) as f64 / 65536.0;
                let x = (f64::from(i) + 0.8 * (part(0) - 0.5)) * spacing;
                let y = (f64::from(j) + 0.8 * (part(16) - 0.5)) * spacing;
                let off = x.hypot(y);
                if off < radius && off > 7.0 {
                    sites.push((x, y, part(32), h));
                }
            }
        }
        let planet = &self;
        let trees = machine::par_map(&sites, 1, machine::threads(), |&(x, y, size, h)| {
            let sea = planet.sea_radius();
            let flat: [f64; 3] =
                std::array::from_fn(|a| up[a] + (east[a] * x + north[a] * y) * M / sea);
            let way = unit(flat).unwrap_or(up);
            let surface = planet.ground_height(way.map(|c| c * sea));
            let anchor = way.map(|c| c * (sea + surface));
            let age = match h >> 48 & 7 {
                0 => Age::Young,
                1 => Age::Old,
                _ => Age::Grown,
            };
            let mut tree =
                Specimen::grow_sized(kind, age, Crowd::Forest, h, anchor, 0.85 + 0.3 * size).tree;
            let ahead = unit(minus(east, way.map(|c| c * dot(east, way)))).unwrap_or(east);
            let across = [
                way[1] * ahead[2] - way[2] * ahead[1],
                way[2] * ahead[0] - way[0] * ahead[2],
                way[0] * ahead[1] - way[1] * ahead[0],
            ];
            tree.frame = [ahead, across, way];
            for p in &mut tree.prims {
                let wood = p.material.0 < u16::from(LEAF_IDS);
                p.material = if wood { bark } else { leaf };
            }
            tree
        });
        self.proto_stand = trees;
        self
    }
}
