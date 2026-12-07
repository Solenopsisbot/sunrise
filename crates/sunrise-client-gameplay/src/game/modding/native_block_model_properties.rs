//! `ClientRenderClientHost::refresh_block_model_properties`: the client-side model properties a
//! mod registered (`RegisterBlockStateModelsEvent::register_model_property`) are asked again
//! and the loaded sections whose blocks pick a model by a changed one remesh.
use crate::game::ClientGame;
use std::collections::HashSet;

impl ClientGame<'_> {
    /// Asks every registered block model property for its current value and gives the catalog
    /// the answers. Returns the properties a block state reads whose value changed. A catalog
    /// no select reads (every pack without a `sunrise:select`) asks no mod.
    pub(in crate::game) fn sync_block_model_properties(&mut self) -> Vec<String> {
        let catalog = &self.client.client_pack.render.model_catalog;
        if catalog.model_properties().next().is_none() {
            return Vec::new();
        }
        let values = sunrise_client_render::mod_block_state_models::model_property_values(&*self);
        self.client
            .client_pack
            .render
            .model_catalog
            .set_model_property_values(values)
    }

    /// [`Self::sync_block_model_properties`], then queues each loaded section holding a block
    /// whose model reads a changed property for remeshing; the others keep their meshes.
    pub(in crate::game) fn refresh_block_model_properties(&mut self) {
        let changed = self.sync_block_model_properties();
        if changed.is_empty() {
            return;
        }
        let selecting: HashSet<u32> = self
            .client
            .client_pack
            .render
            .model_catalog
            .states_selecting(&changed)
            .into_iter()
            .collect();
        let dirty = sections_holding(
            self.common
                .world
                .chunks
                .iter()
                .map(|(&column, chunk)| (column, &**chunk)),
            &selecting,
        );
        for section in dirty {
            self.common.world.dirty_sections.insert(section);
        }
    }
}

/// The sections, as `(chunk x, section index, chunk z)`, of `columns` that hold a block state of
/// `selecting`. A section whose palette holds none is passed over whole.
fn sections_holding<'a>(
    columns: impl Iterator<Item = ((i32, i32), &'a sunrise_level::chunk::Chunk)>,
    selecting: &HashSet<u32>,
) -> Vec<(i32, i32, i32)> {
    let mut found = Vec::new();
    for ((cx, cz), chunk) in columns {
        for (section, blocks) in chunk.sections.iter().enumerate() {
            if blocks.blocks.maybe_has(|state| selecting.contains(&state)) {
                found.push((cx, section as i32, cz));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunrise_level::chunk::Chunk;

    /// Only the sections holding a state some select reads are queued; a section with other
    /// blocks, and one with none, keep their meshes.
    #[test]
    fn only_sections_holding_a_selecting_state_are_queued() {
        let mut gore = Chunk::empty(2, -1);
        let mut plain = Chunk::empty(0, 0);
        // Section index 1 and 3 of the gore column hold states 40 and 41; 40 is the one selecting.
        gore.set(33, gore.min_y() + 16, -10, 40);
        gore.set(33, gore.min_y() + 48, -10, 41);
        gore.set(33, gore.min_y() + 49, -11, 40);
        plain.set(1, plain.min_y() + 16, 1, 41);
        let columns = || [((2, -1), &gore), ((0, 0), &plain)].into_iter();
        let selecting = HashSet::from([40]);
        assert_eq!(
            sections_holding(columns(), &selecting),
            [(2, 1, -1), (2, 3, -1)]
        );
        // No selecting state anywhere: nothing is queued.
        assert!(sections_holding(columns(), &HashSet::new()).is_empty());
        assert!(sections_holding(columns(), &HashSet::from([99])).is_empty());
    }

    /// With no select in the catalog a refresh asks no mod and queues nothing.
    #[test]
    #[ignore = "daily"]
    fn refresh_with_no_select_queues_nothing() {
        use crate::game::native_entity_refs::tests::with_game_role_client;
        sunrise_gameplay_common::game::in_own_process(
            "game::client_side::native_block_model_properties::tests::refresh_with_no_select_queues_nothing",
            || {
                with_game_role_client(
                    crate::prepared_test_root::prepared_root(&[]),
                    sunrise_gameplay_common::game::execution_role::ExecutionRole::Client,
                    |game| {
                        game.common.world.dirty_sections.clear();
                        assert!(game.sync_block_model_properties().is_empty());
                        game.refresh_block_model_properties();
                        assert!(game.common.world.dirty_sections.is_empty());
                    },
                );
            },
        );
    }
}
