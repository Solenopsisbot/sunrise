//! Per-position tint values a client mod attaches to a block
//! (`ClientRenderClientHost::set_block_tint_data`), kept in each column
//! (`Chunk::tint_data`) so the meshing workers read them through
//! `BlockAndTintGetter::block_tint_data` without touching block entities.
use super::World;
use mod_api::BlockTintDataError;
use std::sync::Arc;

impl World {
    /// `data` replaces the tint values of the block at (`x`, `y`, `z`); an empty slice clears
    /// them. When they change, the block's section is meshed again. `NotLoaded` outside the
    /// resident columns or the world's height, with nothing changed.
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
        let stored = &mut Arc::make_mut(chunk).tint_data;
        if data.is_empty() {
            stored.remove(&cell);
        } else {
            stored.insert(cell, data.into());
        }
        self.dirty_sections
            .insert((key.0, (cell >> 12) as i32, key.1));
        Ok(())
    }

    /// The tint values of the block at (`x`, `y`, `z`), empty for none.
    pub fn tint_data(&self, x: i32, y: i32, z: i32) -> &[u32] {
        self.chunks
            .get(&(x >> 4, z >> 4))
            .and_then(|chunk| chunk.tint_data.get(&chunk.dynamic_cell(x, y, z)?))
            .map_or(&[], |data| &data[..])
    }

    /// Every column's tint values dropped, their sections meshed again: the player's level
    /// changed, and the mods' values were for the level left.
    pub fn clear_tint_data(&mut self) {
        for chunk in self.chunks.values_mut() {
            if chunk.tint_data.is_empty() {
                continue;
            }
            let key = (chunk.x, chunk.z);
            let chunk = Arc::make_mut(chunk);
            for cell in chunk.tint_data.keys() {
                self.dirty_sections
                    .insert((key.0, (cell >> 12) as i32, key.1));
            }
            chunk.tint_data.clear();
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
}
