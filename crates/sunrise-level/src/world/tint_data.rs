//! Client per-position block tint values (`Chunk::tint_data`) read by meshing workers.
use super::World;
use mod_api::BlockTintDataError;
use std::sync::Arc;

impl World {
    /// Replace or clear tint values at `(x, y, z)`, dirtying its section and border neighbours on change.
    pub fn set_tint_data(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        data: &[u32],
    ) -> Result<(), BlockTintDataError> {
        let key = (x >> 4, z >> 4);
        let Some(chunk) = self.chunks.get_mut(&key) else {
            return Err(BlockTintDataError::NotLoaded);
        };
        let Some(cell) = chunk.dynamic_cell(x, y, z) else {
            return Err(BlockTintDataError::NotLoaded);
        };
        let held = chunk.tint_data.get(&cell).map_or(&[][..], |held| &held[..]);
        if held == data {
            return Ok(());
        }
        let (min_y, sections) = (chunk.min_y(), chunk.sections.len() as i32);
        let stored = &mut Arc::make_mut(chunk).tint_data;
        if data.is_empty() {
            stored.remove(&cell);
        } else {
            stored.insert(cell, data.into());
        }
        self.mark_remesh_at(x, y, z, min_y, sections, false);
        Ok(())
    }

    /// The tint values of the block at (`x`, `y`, `z`), empty for none.
    pub fn tint_data(&self, x: i32, y: i32, z: i32) -> &[u32] {
        self.chunks
            .get(&(x >> 4, z >> 4))
            .and_then(|chunk| chunk.tint_data.get(&chunk.dynamic_cell(x, y, z)?))
            .map_or(&[], |data| &data[..])
    }

    /// Drop all tint values across loaded columns and dirty their sections and border neighbours.
    pub fn clear_tint_data(&mut self) {
        let mut cells = Vec::new();
        for chunk in self.chunks.values_mut() {
            if chunk.tint_data.is_empty() {
                continue;
            }
            let (cx, cz, min_y, sections) =
                (chunk.x, chunk.z, chunk.min_y(), chunk.sections.len() as i32);
            let chunk = Arc::make_mut(chunk);
            for &cell in chunk.tint_data.keys() {
                let (lx, y, lz) = chunk.dynamic_cell_coords(cell);
                cells.push((
                    cx * 16 + i32::from(lx),
                    y,
                    cz * 16 + i32::from(lz),
                    min_y,
                    sections,
                ));
            }
            chunk.tint_data.clear();
        }
        for (x, y, z, min_y, sections) in cells {
            self.mark_remesh_at(x, y, z, min_y, sections, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::Chunk;
    use sunrise_world::registry::BlockStateId;

    const STONE: BlockStateId = BlockStateId(1);
    const DIRT: BlockStateId = BlockStateId(2);

    /// Columns (0, 0) and (1, 0), stone at y 70 of x 3, z 5.
    fn world() -> World {
        let mut world = World::new(BlockStateId(0), 0);
        for x in 0..2 {
            world.chunks.insert((x, 0), Arc::new(Chunk::empty(x, 0)));
        }
        world.set(3, 70, 5, STONE).unwrap();
        world.dirty_sections.clear();
        world
    }

    /// The section index of y 70 in a vanilla column (minimum y -64).
    const SECTION: i32 = (70 + 64) >> 4;

    #[test]
    fn set_replace_clear_and_idempotent_calls_dirty_only_on_change() {
        let mut world = world();
        world.set_tint_data(3, 70, 5, &[0xFF_3366, 42]).unwrap();
        assert_eq!(world.tint_data(3, 70, 5), [0xFF_3366, 42]);
        assert!(world.dirty_sections.contains(&(0, SECTION, 0)));
        assert_eq!(
            world.dirty_sections.len(),
            1,
            "only the block's own section"
        );
        world.dirty_sections.clear();

        world.set_tint_data(3, 70, 5, &[0x11_2233]).unwrap();
        assert_eq!(world.tint_data(3, 70, 5), [0x11_2233]);
        assert!(world.dirty_sections.contains(&(0, SECTION, 0)));
        world.dirty_sections.clear();

        // The same list again changes nothing and meshes nothing.
        world.set_tint_data(3, 70, 5, &[0x11_2233]).unwrap();
        assert!(world.dirty_sections.is_empty());
        assert!(
            world.tint_data(3, 71, 5).is_empty(),
            "data is the position's own"
        );

        world.set_tint_data(3, 70, 5, &[]).unwrap();
        assert!(world.tint_data(3, 70, 5).is_empty());
        assert!(world.chunks.get(&(0, 0)).unwrap().tint_data.is_empty());
        assert!(world.dirty_sections.contains(&(0, SECTION, 0)));
        world.dirty_sections.clear();

        world.set_tint_data(3, 70, 5, &[]).unwrap();
        assert!(
            world.dirty_sections.is_empty(),
            "clearing nothing meshes nothing"
        );
    }

    #[test]
    fn outside_loaded_columns_or_height_returns_not_loaded() {
        let mut world = world();
        assert_eq!(
            world.set_tint_data(40, 70, 5, &[0xAA_BBCC]),
            Err(BlockTintDataError::NotLoaded),
            "no column there"
        );
        assert_eq!(
            world.set_tint_data(3, 320, 5, &[0xAA_BBCC]),
            Err(BlockTintDataError::NotLoaded),
            "above the build height"
        );
        assert!(world.dirty_sections.is_empty());
    }

    #[test]
    fn block_state_change_drops_only_changed_cells_tint_data() {
        let mut world = world();
        world.set_tint_data(3, 70, 5, &[0xAA_0000]).unwrap();
        world.set_tint_data(4, 70, 5, &[0x00_BB00]).unwrap();
        // The same state again is no change.
        world.set(3, 70, 5, STONE).unwrap();
        assert_eq!(world.tint_data(3, 70, 5), [0xAA_0000]);
        world.set(3, 70, 5, DIRT).unwrap();
        assert!(world.tint_data(3, 70, 5).is_empty());
        assert_eq!(
            world.tint_data(4, 70, 5),
            [0x00_BB00],
            "its neighbour's stays"
        );
        // A bulk edit drops the data of the cells it changes and only those.
        world.set_tint_data(3, 70, 5, &[0xAA_0000]).unwrap();
        let section = SECTION as usize;
        let chunk = Arc::make_mut(world.chunks.get_mut(&(0, 0)).unwrap());
        let mut values: [u32; 4096] = std::array::from_fn(|i| chunk.sections[section].get(i));
        values[crate::chunk::index(4, 70, 5)] = DIRT.0;
        chunk.replace_blocks(section, &values);
        assert_eq!(world.tint_data(3, 70, 5), [0xAA_0000]);
        assert!(world.tint_data(4, 70, 5).is_empty());
    }

    #[test]
    fn tint_data_needs_no_block_entity_and_goes_with_its_column() {
        let mut world = world();
        world.set_tint_data(3, 70, 5, &[0x12_3456]).unwrap();
        world.set_tint_data(17, 70, 5, &[0x78_9ABC]).unwrap();
        world.chunks.remove(&(0, 0));
        assert!(world.tint_data(3, 70, 5).is_empty());
        world.chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        assert!(world.tint_data(3, 70, 5).is_empty());
        assert_eq!(world.tint_data(17, 70, 5), [0x78_9ABC]);
    }

    #[test]
    fn level_change_clears_all_tint_data_and_dirties_its_sections() {
        let mut world = world();
        world.set_tint_data(3, 70, 5, &[0x12_3456]).unwrap();
        world.set_tint_data(17, 10, 5, &[0x78_9ABC]).unwrap();
        world.dirty_sections.clear();
        world.clear_tint_data();
        assert!(world.tint_data(3, 70, 5).is_empty());
        assert!(world.tint_data(17, 10, 5).is_empty());
        assert!(world.dirty_sections.contains(&(0, SECTION, 0)));
        assert!(world.dirty_sections.contains(&(1, (10 + 64) >> 4, 0)));
        assert_eq!(world.dirty_sections.len(), 2);
    }

    #[test]
    fn resent_column_keeps_tint_data_at_unchanged_cells_only() {
        let mut world = world();
        world.set(4, 70, 5, STONE).unwrap();
        world.set_tint_data(3, 70, 5, &[0x11_2233]).unwrap();
        world.set_tint_data(4, 70, 5, &[0x44_5566]).unwrap();

        let old = world.chunks.get(&(0, 0)).unwrap().clone();
        let mut resent = Chunk::empty(0, 0);
        resent.set(3, 70, 5, DIRT.0);
        resent.set(4, 70, 5, STONE.0);
        crate::chunk_streamer::take_resent_column(&mut world, &old, resent, false);

        assert!(world.tint_data(3, 70, 5).is_empty());
        assert_eq!(world.tint_data(4, 70, 5), [0x44_5566]);
    }

    #[test]
    fn edge_tint_data_updates_clears_and_unloads_dirty_adjacent_sections() {
        let mut world = world();
        // Horizontal chunk border: (16, 70, 5) is local x=0 in column (1, 0), adjacent to (0, 0).
        world.set_tint_data(16, 70, 5, &[0x11_2233]).unwrap();
        assert!(world.dirty_sections.contains(&(1, SECTION, 0)));
        assert!(world.dirty_sections.contains(&(0, SECTION, 0)));
        assert_eq!(world.dirty_sections.len(), 2);
        world.dirty_sections.clear();

        // Updating and clearing the border cell both dirty the adjacent chunk section.
        world.set_tint_data(16, 70, 5, &[0x44_5566]).unwrap();
        assert!(world.dirty_sections.contains(&(1, SECTION, 0)));
        assert!(world.dirty_sections.contains(&(0, SECTION, 0)));
        world.dirty_sections.clear();

        world.set_tint_data(16, 70, 5, &[]).unwrap();
        assert!(world.dirty_sections.contains(&(1, SECTION, 0)));
        assert!(world.dirty_sections.contains(&(0, SECTION, 0)));
        world.dirty_sections.clear();

        // Vertical section borders: y=64 is local y=0 (section below), y=79 is local y=15 (above).
        world.set_tint_data(3, 64, 5, &[0xAA_BBCC]).unwrap();
        assert!(world.dirty_sections.contains(&(0, SECTION, 0)));
        assert!(world.dirty_sections.contains(&(0, SECTION - 1, 0)));
        assert_eq!(world.dirty_sections.len(), 2);
        world.dirty_sections.clear();

        world.set_tint_data(3, 79, 5, &[0xDD_EEFF]).unwrap();
        assert!(world.dirty_sections.contains(&(0, SECTION, 0)));
        assert!(world.dirty_sections.contains(&(0, SECTION + 1, 0)));
        assert_eq!(world.dirty_sections.len(), 2);
        world.dirty_sections.clear();

        // 3D corner (15, 79, 15) dirties all 8 sections sharing that corner.
        world.set_tint_data(15, 79, 15, &[0x12_3456]).unwrap();
        for dx in 0..=1 {
            for dy in 0..=1 {
                for dz in 0..=1 {
                    assert!(world.dirty_sections.contains(&(dx, SECTION + dy, dz)));
                }
            }
        }
        assert_eq!(world.dirty_sections.len(), 8);
        world.dirty_sections.clear();

        // `clear_tint_data` dirties border neighbours of cleared edge cells.
        world.set_tint_data(16, 70, 5, &[0x77_8899]).unwrap();
        world.dirty_sections.clear();
        world.clear_tint_data();
        assert!(world.dirty_sections.contains(&(1, SECTION, 0)));
        assert!(world.dirty_sections.contains(&(0, SECTION, 0)));
        world.dirty_sections.clear();

        // Unloading a column with edge tint data dirties the surviving neighbour section.
        world.set_tint_data(16, 70, 5, &[0x77_8899]).unwrap();
        world.dirty_sections.clear();
        world.unload_chunk((1, 0));
        assert!(world.dirty_sections.contains(&(0, SECTION, 0)));
    }
}
