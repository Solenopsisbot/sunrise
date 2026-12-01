use std::sync::Arc;
use sunrise_level::datapack::{DataPack, DataPacks};

/// The world's pack stack: the built-in pack, the packs of
/// `<world>/datapacks` and the resources root's feature packs, with the
/// enabled ids from `datapacks.json` (`PackRepository.reload`). `"vanilla"`
/// is one of those enabled ids; the built-in pack loads at its position.
pub struct PackStack {
    pub builtin: Option<DataPack>,
    pub content: DataPack,
    pub packs: Vec<Arc<DataPack>>,
    pub enabled: Vec<String>,
    /// The feature flags the stack was selected for: the incoming world's, also on its first
    /// open, before `self.level` holds them (what `neoforge:feature_flags_enabled` reads).
    pub features: Vec<String>,
}
impl PackStack {
    pub fn new(
        builtin_source: &sunrise_assets::resource_source::ResourceSource,
        content_source: &sunrise_assets::resource_source::ResourceSource,
        vanilla_disabled: bool,
        packs: Vec<DataPack>,
        enabled: Vec<String>,
        enabled_features: &[String],
    ) -> Self {
        // The built-in pack is an ordinary ordered entry of the selection:
        // `enabled` names it (`"vanilla"`) where it loads. The pack is always
        // built and the selection decides, because `enabled` can be rebuilt
        // after construction (`/datapack`). `vanilla_disabled` only strips the
        // entry for a caller that built `enabled` without `datapacks.json`.
        let mut enabled = enabled;
        if vanilla_disabled {
            enabled.retain(|id| id != "vanilla");
        }
        Self {
            content: DataPack::from_source("sunrise-content".into(), content_source.clone()),
            builtin: Some(DataPack::from_source(
                "vanilla".into(),
                builtin_source.clone(),
            )),
            packs: packs.into_iter().map(Arc::new).collect(),
            enabled,
            features: enabled_features.to_vec(),
        }
    }

    /// Whether the world's selection keeps the built-in `vanilla` pack.
    pub fn vanilla_enabled(&self) -> bool {
        self.enabled.iter().any(|id| id == "vanilla")
    }

    /// The enabled packs other than the built-in one, in `enabled` order, later
    /// overriding earlier. The built-in pack is reached through
    /// [`Self::selected_packs`] at `"vanilla"`'s place in the selection.
    pub fn enabled_packs(&self) -> impl Iterator<Item = &DataPack> {
        self.enabled
            .iter()
            .filter(|id| id.as_str() != "vanilla")
            .filter_map(|id| self.packs.iter().find(|p| &p.id == id).map(Arc::as_ref))
    }

    /// The selected packs in `enabled` order, later overriding earlier, with
    /// the built-in pack at `"vanilla"`'s position: `PackRepository.openAllSelected`
    /// keeps the selected order, `vanilla` among it.
    pub fn selected_packs(&self) -> impl Iterator<Item = &DataPack> {
        self.enabled.iter().filter_map(|id| {
            if id == "vanilla" {
                self.builtin.as_ref()
            } else {
                self.packs.iter().find(|p| &p.id == id).map(Arc::as_ref)
            }
        })
    }

    /// The merged view of this load's data, lowest layer first: each content mod
    /// and what native mods contribute (`native_data_pack_files`, as the layer
    /// `mod_files`), then the selected packs in selection order with the built-in
    /// pack at `"vanilla"`'s place. The mod layers sit directly above the built-in
    /// pack, so a pack selected before `"vanilla"` is overridden by vanilla (and
    /// by the mods) while a pack selected after it overrides both, as vanilla's
    /// `DataPackConfig` order means. `Game` builds it on a world's first open and
    /// on `/reload`, so the mods are asked once per load.
    pub fn data_packs(&self, contributed: Vec<(String, Vec<u8>)>) -> DataPacks {
        let mut mod_layers: Vec<DataPack> = Vec::new();
        let mods = self.content.source().named_sources();
        if mods.is_empty() {
            mod_layers.push(self.content.clone());
        } else {
            mod_layers.extend(
                mods.iter()
                    .map(|(id, source)| DataPack::from_source(id.clone(), source.clone())),
            );
        }
        let mut files = std::collections::BTreeMap::new();
        for (key, bytes) in contributed {
            if !sunrise_sim::lan::data::is_pack_registry_file(&key)
                && let Err(e) = serde_json::from_slice::<Box<serde_json::value::RawValue>>(&bytes)
            {
                log::warn!(
                    "Sunrise: a native mod's data pack file {key} is not JSON, skipped: {e}"
                );
                continue;
            }
            // The key is `<kind>/<namespace>:<path>` without `.json`.
            let Some((kind_and_namespace, path)) = key.split_once(':') else {
                log::warn!(
                    "Sunrise: a native mod's data pack file {key} has no namespace, skipped"
                );
                continue;
            };
            let Some((kind, namespace)) = kind_and_namespace.rsplit_once('/') else {
                log::warn!("Sunrise: a native mod's data pack file {key} has no kind, skipped");
                continue;
            };
            files.insert(
                format!("data/{namespace}/{kind}/{path}.json"),
                sunrise_assets::resource_source::Resource::bytes(bytes),
            );
        }
        mod_layers.push(DataPack::from_source(
            "mod_files".into(),
            sunrise_assets::resource_source::ResourceSource::indexed(files),
        ));
        let mut layers: Vec<DataPack> = Vec::new();
        let mut mods_placed = false;
        for id in &self.enabled {
            if id == "vanilla" {
                if let Some(builtin) = &self.builtin {
                    layers.push(builtin.clone());
                }
                layers.append(&mut mod_layers);
                mods_placed = true;
            } else if let Some(pack) = self.packs.iter().find(|p| &p.id == id) {
                layers.push((**pack).clone());
            }
        }
        if !mods_placed {
            // No built-in pack in the selection: the mod layers stay lowest.
            layers.splice(0..0, mod_layers);
        }
        DataPacks::new(&layers.iter().collect::<Vec<_>>())
    }
}
