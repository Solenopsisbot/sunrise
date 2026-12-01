//! Resource readers for native mods through the game's selected pack stacks.
use crate::game::side_ops::modapi_modding::SideOps as ModdingSideOps;
use mod_api::{Identifier, PackType, ResourceOpenError};
use std::collections::BTreeSet;
use std::io::Read;
use sunrise_assets::resource_source::{ResourcePath, ResourceSource};

pub trait NativeResourceReads<'g>: crate::game::SideGame<'g> {
    fn open_resource<'a>(
        &'a self,
        pack_type: PackType,
        identifier: &Identifier,
    ) -> Result<Option<Box<dyn Read + 'a>>, ResourceOpenError>
    where
        'g: 'a,
    {
        match pack_type {
            PackType::ClientResources if self.options.execution_role.is_client() => {
                let name = format!("assets/{}/{}", identifier.namespace(), identifier.path());
                let Some(path) = ResourcePath::new(&name) else {
                    return Ok(None);
                };
                self.pack.source.raw_pack_files().open_resource(path)
            }
            PackType::ServerData => {
                // Read the server's own merged, filtered view (`DataPacks`) once it has one:
                // a higher pack's `filter` hides lower copies there, and a native mod's
                // `DataPackFiles` contribution is a layer of it. Before the first load, or on
                // a client, fall back to the raw layers.
                if let Some(data) = ModdingSideOps::side_server_data_packs(self.side_state()) {
                    return data.open(identifier).map_err(ResourceOpenError::Io);
                }
                ModdingSideOps::side_open_server_data_resource(
                    self.side_state(),
                    self.options.execution_role.is_logical_server(),
                    &self.pack.data_changes,
                    (!self.side_vanilla_data_disabled()).then_some(&self.pack.data_source),
                    identifier,
                )
            }
            _ => return Ok(None),
        }
        .map_err(ResourceOpenError::Io)
    }

    /// `pack_type`'s top folder and its stack, lowest priority first. Client
    /// resources are already resolved into `PackResources::source` by
    /// `packs::resources` (filters and overrides included, each pack's copy kept
    /// as a layer); server data is stacked here in vanilla's priority order: the
    /// game's own data unless `minecraft:vanilla` is disabled, then the mods'
    /// content root, then the selected world packs (later overrides earlier).
    /// None on a server for client resources: only a client selects asset packs.
    ///
    /// This is the fallback for a server-data read before the server has published its
    /// merged `DataPacks` view (and the client's own read): [`Self::resource_stack`] and
    /// [`Self::list_resources`] prefer that view.
    fn resource_stack_sources<'__loan>(
        &'__loan self,
        pack_type: PackType,
    ) -> Option<(&'static str, Vec<&'__loan ResourceSource>)>
    where
        'g: '__loan,
    {
        Some(if pack_type == PackType::ClientResources {
            if !self.options.execution_role.is_client() {
                return None;
            }
            ("assets", vec![&self.pack.source])
        } else {
            let mut sources = Vec::new();
            if !self.side_vanilla_data_disabled() {
                sources.push(&self.pack.data_source);
            }
            sources.push(&self.pack.data_changes);
            if self.options.execution_role.is_logical_server() {
                ModdingSideOps::side_append_function_pack_sources(self.side_state(), &mut sources);
            }
            ("data", sources)
        })
    }

    /// `ResourceManager.getResourceStack`: every copy of `identifier`, lowest first.
    fn resource_stack(&self, pack_type: PackType, identifier: &Identifier) -> Vec<Vec<u8>> {
        if pack_type == PackType::ServerData
            && let Some(data) = ModdingSideOps::side_server_data_packs(self.side_state())
        {
            return data
                .stack(identifier)
                .into_iter()
                .filter_map(|(_, copy)| copy.read().ok())
                .collect();
        }
        let Some((top, sources)) = self.resource_stack_sources(pack_type) else {
            return Vec::new();
        };
        let name = format!("{top}/{}/{}", identifier.namespace(), identifier.path());
        sources
            .iter()
            .flat_map(|source| source.stack(&name))
            .filter_map(|copy| copy.read().ok())
            .collect()
    }

    /// `ResourceManager.listResources`: the names under `directory` in every namespace whose
    /// path ends in `suffix`, in `Identifier.compareTo` order (path, then namespace).
    fn list_resources(
        &self,
        pack_type: PackType,
        directory: &str,
        suffix: &str,
    ) -> Vec<Identifier> {
        if pack_type == PackType::ServerData
            && let Some(data) = ModdingSideOps::side_server_data_packs(self.side_state())
        {
            // `DataPacks::list` is `listResources`'s merged view; metadata files are never
            // listed, as `FallbackResourceManager.listResources` keeps them apart.
            return data
                .list(directory, suffix)
                .into_iter()
                .filter(|id| !id.path().ends_with(".mcmeta"))
                .collect();
        }
        let Some((top, sources)) = self.resource_stack_sources(pack_type) else {
            return Vec::new();
        };
        let mut found = BTreeSet::new();
        for source in sources {
            for namespace in source.namespaces(top) {
                let root = format!("{top}/{namespace}/");
                let under = match directory {
                    "" => root.clone(),
                    directory => format!("{root}{directory}/"),
                };
                found.extend(
                    source
                        .list(&under)
                        .iter()
                        .filter_map(|name| name.strip_prefix(&root))
                        .filter(|path| path.ends_with(suffix) && !path.ends_with(".mcmeta"))
                        .filter_map(|path| Identifier::from_parts(&namespace, path).ok()),
                );
            }
        }
        found.into_iter().collect()
    }
}

impl<'g, G: crate::game::SideGame<'g>> NativeResourceReads<'g> for G {}

use crate::game::side_ops::modapi_modding::ModapiModdingSideGameExt as _;
