// The emissive Voxels as lights that are sampled directly (#54, #405, ADR 0005, "Emissive Voxels"):
// the buffer that crates/render/src/emitters.rs builds (keep the layout in step with it), and the
// functions the views take light from emitters with. Used after trace.wgsl, common.wgsl and
// sampling.wgsl.
//
// An emitter is a box of Voxels of one emissive Material (`EmitterBox`). The boxes are in a balanced
// binary light tree (`EmitterNode`): from the root, a sample chooses a child in proportion to the
// child's emitted power over its squared distance to the shaded point (and its own area, so a
// close or enclosing node is finite), until it reaches a leaf's box. Then it picks a point over the
// solid angle the box's faces cover as seen from the point (`sample_emitter`). That direction has
// the same density wherever in the solid angle it points, so an emitter that is close cannot make a
// speckle. `emitter_hit_pdf` is the density with which the sampling would have chosen the direction
// of a ray that hit a box: the product of the path's choices down the tree, times the box's solid
// angle. The Reference weighs the bounce ray against it (the balance heuristic, as for the sky) and
// Primary uses it to leave out of its bounce rays the light that its own emitter sample counts.
//
// Every one of them works in a box's own frame, relative to its first Voxel, so the numbers stay
// small wherever the box is: a point is `vec3<f32>(start.cell - box.lo) + start.origin`. A node's
// power and area are stored in its words as f32 bits.

@group(1) @binding(18) var<storage, read> emitters: array<u32>;

// Keep in step with NODE_WORDS, BOX_WORDS and LEAF_FLAG in emitters.rs.
const EMITTER_NODE_WORDS = 10u;
const EMITTER_BOX_WORDS = 8u;
const EMITTER_LEAF = 0xffffffffu;
// The tree is balanced by the builder, so its depth is at most the ceiling's log2 (17 for 131072
// boxes) plus the root; 32 leaves room for a stack entry at every level in a depth-first walk.
const EMITTER_MAX_DEPTH = 32u;
const EMITTER_STACK = 32u;
// How far outside its box a hit still counts as on it, in Voxels: the rounding of a hit's position.
const EMITTER_HIT_SLACK = 2e-3;

struct EmitterBox {
    lo: vec3<i32>,
    hi: vec3<i32>,
    material: u32,
}

struct EmitterNode {
    lo: vec3<i32>,
    hi: vec3<i32>,
    left: u32,
    right: u32,
    power: f32,
    area: f32,
}

fn emitter_box(index: u32) -> EmitterBox {
    let at = emitters[2] + index * EMITTER_BOX_WORDS;
    var b: EmitterBox;
    b.lo = bitcast<vec3<i32>>(vec3<u32>(emitters[at], emitters[at + 1u], emitters[at + 2u]));
    b.material = emitters[at + 3u];
    b.hi = bitcast<vec3<i32>>(vec3<u32>(emitters[at + 4u], emitters[at + 5u], emitters[at + 6u]));
    return b;
}

fn emitter_node(index: u32) -> EmitterNode {
    let at = 4u + index * EMITTER_NODE_WORDS;
    var n: EmitterNode;
    n.lo = bitcast<vec3<i32>>(vec3<u32>(emitters[at], emitters[at + 1u], emitters[at + 2u]));
    n.hi = bitcast<vec3<i32>>(vec3<u32>(emitters[at + 3u], emitters[at + 4u], emitters[at + 5u]));
    n.left = emitters[at + 6u];
    n.right = emitters[at + 7u];
    n.power = bitcast<f32>(emitters[at + 8u]);
    n.area = bitcast<f32>(emitters[at + 9u]);
    return n;
}

fn component(v: vec3<f32>, axis: u32) -> f32 {
    if axis == 0u {
        return v.x;
    }
    if axis == 1u {
        return v.y;
    }
    return v.z;
}

fn contains_voxel(b: EmitterBox, voxel: vec3<i32>) -> bool {
    return all(voxel >= b.lo) && all(voxel < b.hi);
}

// Whether a hit found by a ray that started in `ray.cell` is on the box (closed, to the rounding of
// the hit's position) and of its Material. A tree still being built again may hold a box whose
// Voxels are gone: what stands there now is not that light.
fn hit_in_box(ray: Ray, hit: Hit, b: EmitterBox) -> bool {
    if hit.material != b.material {
        return false;
    }
    let p = vec3<f32>(ray.cell - b.lo) + hit.position;
    let size = vec3<f32>(b.hi - b.lo);
    return all(p >= vec3<f32>(-EMITTER_HIT_SLACK)) && all(p <= size + vec3<f32>(EMITTER_HIT_SLACK));
}

// How much a box counts in choosing it, for a point `o` in the box's frame: its light times a
// stand-in for the solid angle it covers (its faces' area that `o` is outside of, over the squared
// distance to it and that area, so that it never passes the light itself). 0 for a point inside the
// box, and for a box that holds `voxel`, the Voxel the shaded point is on: its light leaves above
// its faces and never reaches itself.
fn box_importance(o: vec3<f32>, b: EmitterBox, voxel: vec3<i32>) -> f32 {
    if contains_voxel(b, voxel) {
        return 0.0;
    }
    let size = vec3<f32>(b.hi - b.lo);
    let outside = max(max(-o, o - size), vec3<f32>(0.0));
    var area = 0.0;
    if outside.x > 0.0 {
        area += size.y * size.z;
    }
    if outside.y > 0.0 {
        area += size.z * size.x;
    }
    if outside.z > 0.0 {
        area += size.x * size.y;
    }
    if area <= 0.0 {
        return 0.0;
    }
    // lighting: Emissive Voxels
    let e = emission(b.material);
    let light = max(e.x, max(e.y, e.z));
    return light * area / (dot(outside, outside) + area);
}

// How much a tree node counts for a point in `start`: a leaf is its box's importance; an internal
// node is its total emitted power over the squared distance to its bounding box and its boxes'
// total area (both stored on it). The same function is used to choose the children in
// `sample_emitter` and to walk the path in `emitter_hit_pdf`, so the two densities are equal.
fn node_importance(start: Ray, node: EmitterNode, voxel: vec3<i32>) -> f32 {
    if node.right == EMITTER_LEAF {
        let b = emitter_box(node.left);
        let o = vec3<f32>(start.cell - b.lo) + start.origin;
        return box_importance(o, b, voxel);
    }
    let size = vec3<f32>(node.hi - node.lo);
    let o = vec3<f32>(start.cell - node.lo) + start.origin;
    let outside = max(max(-o, o - size), vec3<f32>(0.0));
    return node.power / (dot(outside, outside) + max(node.area, 1.0));
}

// The largest f32 below 1.
const EMITTER_ONE_BELOW = 0.99999994;

// The face of the box on `axis` that `o` is outside of, as seen from `o`: its rectangle for
// `sph_quad`, which has no solid angle where `o` is between the box's two faces along that axis.
fn box_face(o: vec3<f32>, size: vec3<f32>, axis: u32) -> SphQuad {
    let b = (axis + 1u) % 3u;
    let c = (axis + 2u) % 3u;
    let along = component(o, axis);
    let extent = component(size, axis);
    var plane = 0.0;
    var z0 = 0.0;
    if along < 0.0 {
        z0 = along;
    } else if along > extent {
        plane = extent;
        z0 = extent - along;
    }
    let x0 = -component(o, b);
    let y0 = -component(o, c);
    return sph_quad(x0, y0, z0, x0 + component(size, b), y0 + component(size, c));
}

// The solid angle of each of the three faces (x, y, z) that `o` is outside of.
fn box_solid_angles(o: vec3<f32>, b: EmitterBox) -> vec3<f32> {
    let size = vec3<f32>(b.hi - b.lo);
    return vec3<f32>(
        box_face(o, size, 0u).solid_angle,
        box_face(o, size, 1u).solid_angle,
        box_face(o, size, 2u).solid_angle,
    );
}

struct EmitterSample {
    // The direction from the point to the sampled point of the box, and the density over solid
    // angle with which it was chosen (0 where nothing was: no tree, no light, or no solid angle).
    dir: vec3<f32>,
    pdf: f32,
    // The box that was chosen and its Material.
    box: u32,
    material: u32,
}

// One emitter chosen by descending the light tree from `start` (a ray's cell and origin: the point
// that leaves the surface of `voxel`). `u` are four numbers in 0..1: the tree's descent, the face,
// and the point of the face.
fn sample_emitter(start: Ray, voxel: vec3<i32>, u: vec4<f32>) -> EmitterSample {
    var s: EmitterSample;
    s.dir = vec3<f32>(0.0, 0.0, 1.0);
    s.pdf = 0.0;
    s.box = 0u;
    s.material = 0u;
    if emitters[1] == 0u {
        return s;
    }
    var node_index = emitters[0];
    var prob = 1.0;
    // What is left of the sample's first number: it chooses a child, and where in the child's share
    // it fell is uniform again and chooses the next, so each level's choice is independent of the
    // last and a leaf's share of the numbers is its probability.
    var rest = u.x;
    var box_index = 0u;
    var leaf = false;
    for (var step = 0u; step < EMITTER_MAX_DEPTH; step++) {
        let node = emitter_node(node_index);
        if node.right == EMITTER_LEAF {
            box_index = node.left;
            leaf = true;
            break;
        }
        let wl = node_importance(start, emitter_node(node.left), voxel);
        let wr = node_importance(start, emitter_node(node.right), voxel);
        let total = wl + wr;
        if total <= 0.0 {
            return s;
        }
        let left = wl / total;
        if rest < left {
            prob *= left;
            rest = rest / left;
            node_index = node.left;
        } else {
            prob *= wr / total;
            rest = (rest - left) / (wr / total);
            node_index = node.right;
        }
        rest = clamp(rest, 0.0, EMITTER_ONE_BELOW);
    }
    if !leaf || prob <= 0.0 {
        return s;
    }
    let b = emitter_box(box_index);
    if contains_voxel(b, voxel) {
        return s;
    }
    let o = vec3<f32>(start.cell - b.lo) + start.origin;
    let size = vec3<f32>(b.hi - b.lo);
    let angles = box_solid_angles(o, b);
    let omega = angles.x + angles.y + angles.z;
    if omega <= 0.0 {
        return s;
    }
    // The face, in proportion to its solid angle, then the point in it.
    var axis = 2u;
    if u.y * omega < angles.x {
        axis = 0u;
    } else if u.y * omega < angles.x + angles.y {
        axis = 1u;
    }
    let q = box_face(o, size, axis);
    if q.solid_angle <= 0.0 {
        return s;
    }
    let xy = sph_quad_sample(q, u.zw);
    var point = o;
    let b_axis = (axis + 1u) % 3u;
    let c_axis = (axis + 2u) % 3u;
    var plane = 0.0;
    if component(o, axis) > component(size, axis) {
        plane = component(size, axis);
    }
    point[axis] = plane;
    point[b_axis] = component(o, b_axis) + xy.x;
    point[c_axis] = component(o, c_axis) + xy.y;
    s.dir = normalize(point - o);
    s.pdf = prob / omega;
    s.box = box_index;
    s.material = b.material;
    return s;
}

// The density over solid angle with which `sample_emitter` would have chosen the direction of a ray
// that went from `ray` (a bounce ray: its cell and origin are where it left the surface of `voxel`)
// to the emissive `hit`; 0 if the tree has no box that `hit` is on. The probability of the leaf is
// the product of the same child choices `sample_emitter` makes, down the path to it; the tree's
// bounding boxes prune the walk to the boxes that can contain the hit.
fn emitter_hit_pdf(ray: Ray, hit: Hit, voxel: vec3<i32>) -> f32 {
    if emitters[1] == 0u {
        return 0.0;
    }
    var stack_node: array<u32, EMITTER_STACK>;
    var stack_prob: array<f32, EMITTER_STACK>;
    stack_node[0] = emitters[0];
    stack_prob[0] = 1.0;
    var top = 1u;
    var found = false;
    var found_box = 0u;
    var found_prob = 0.0;
    while top > 0u {
        top -= 1u;
        let ni = stack_node[top];
        let p = stack_prob[top];
        let node = emitter_node(ni);
        let hp = vec3<f32>(ray.cell - node.lo) + hit.position;
        let nsize = vec3<f32>(node.hi - node.lo);
        if any(hp < vec3<f32>(-EMITTER_HIT_SLACK)) || any(hp > nsize + vec3<f32>(EMITTER_HIT_SLACK)) {
            continue;
        }
        if node.right == EMITTER_LEAF {
            let b = emitter_box(node.left);
            if !contains_voxel(b, voxel) && hit_in_box(ray, hit, b) {
                found = true;
                found_box = node.left;
                found_prob = p;
                break;
            }
            continue;
        }
        let wl = node_importance(ray, emitter_node(node.left), voxel);
        let wr = node_importance(ray, emitter_node(node.right), voxel);
        let total = wl + wr;
        if total <= 0.0 {
            continue;
        }
        if wr > 0.0 && top < EMITTER_STACK {
            stack_node[top] = node.right;
            stack_prob[top] = p * wr / total;
            top += 1u;
        }
        if wl > 0.0 && top < EMITTER_STACK {
            stack_node[top] = node.left;
            stack_prob[top] = p * wl / total;
            top += 1u;
        }
    }
    if !found || found_prob <= 0.0 {
        return 0.0;
    }
    let b = emitter_box(found_box);
    let o = vec3<f32>(ray.cell - b.lo) + ray.origin;
    let angles = box_solid_angles(o, b);
    let omega = angles.x + angles.y + angles.z;
    if omega <= 0.0 {
        return 0.0;
    }
    return found_prob / omega;
}
