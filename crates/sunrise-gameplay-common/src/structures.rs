//! Which structures contain a position, from the chunk's structure references and the generator's cached starts.

use std::sync::Arc;

/// Structure ids reaching a position, each with whether a piece holds it.
pub type StructuresReaching = smallvec::SmallVec<[(Arc<str>, bool); 1]>;

/// The structures reaching `pos` (id, inside a piece) over the world's chunks and, asked only when a chunk refers to a structure, the terrain that locates the starts.
pub fn structures_reaching_in(
    world: &sunrise_level::world::World,
    locator: &dyn Fn() -> Option<std::sync::Arc<sunrise_sim::vanillagen::VanillaTerrain>>,
    pos: [i32; 3],
    wanted: &dyn Fn(&str) -> bool,
) -> StructuresReaching {
    let Some(chunk) = world.chunks.get(&(pos[0] >> 4, pos[2] >> 4)) else {
        return StructuresReaching::new();
    };
    if chunk.structure_refs.is_empty() {
        return StructuresReaching::new();
    }
    let Some(locator) = locator() else {
        return StructuresReaching::new();
    };
    let mut out = StructuresReaching::new();
    for (id, (sx, sz)) in &chunk.structure_refs {
        if !wanted(id) {
            continue;
        }
        for start in locator.starts_at(*sx, *sz) {
            if *start.name != **id || !start.bounding_box.is_inside(pos) {
                continue;
            }
            let piece = start.pieces.iter().any(|p| p.bounding_box().is_inside(pos));
            match out.iter_mut().find(|(n, _)| **n == *start.name) {
                Some(e) => e.1 |= piece,
                None => out.push((id.clone(), piece)),
            }
        }
    }
    out
}
