//! The integrated command inventory shares the frozen custom statistic and
//! declared sound event ids.

impl crate::game::CommonGame<'_> {
    pub(super) fn sync_stat_registries(&mut self) {
        self.ui.registries.sync_damage_type_ids();
        let custom = mod_api::__private::custom_stat_declarations();
        if !custom.is_empty() {
            let entry = self
                .ui
                .registries
                .by_registry
                .entry("minecraft:custom_stat".into())
                .or_default();
            for id in custom {
                if !entry.ids.contains(id) {
                    entry.ids.push(id.clone());
                }
            }
        }
        self.sync_sound_event_registries();
    }

    fn sync_sound_event_registries(&mut self) {
        let declared = mod_api::__private::sound_event_declarations();
        if declared.is_empty() {
            return;
        }
        for declaration in declared {
            if !self.ui.registries.sounds.contains(&declaration.id) {
                self.ui.registries.sounds.push(declaration.id.clone());
            }
        }
        self.ui.registries.sounds.sort();
        self.ui.registries.sounds.dedup();
        let entry = self
            .ui
            .registries
            .by_registry
            .entry("minecraft:sound_event".into())
            .or_default();
        for declaration in declared {
            if !entry.ids.contains(&declaration.id) {
                entry.ids.push(declaration.id.clone());
            }
        }
        entry.ids.sort();
        entry.ids.dedup();
    }
}
