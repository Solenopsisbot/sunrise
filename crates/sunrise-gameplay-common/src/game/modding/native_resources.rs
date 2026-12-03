//! Resource readers for native mods through the game's selected pack stacks.
use crate::game::side_ops::modapi_modding::SideOps as ModdingSideOps;
use mod_api::{Identifier, PackType, ResourceOpenError};
use std::collections::BTreeSet;
use std::io::Read;
use sunrise_assets::resource_source::ResourcePath;
use sunrise_level::datapack::DataPacks;

fn open_server_data<'a>(
    data: Option<&'a DataPacks>,
    identifier: &Identifier,
) -> Result<Option<Box<dyn Read + 'a>>, ResourceOpenError> {
    match data {
        Some(data) => data.open(identifier).map_err(ResourceOpenError::Io),
        None => Ok(None),
    }
}

fn server_data_stack(data: Option<&DataPacks>, identifier: &Identifier) -> Vec<Vec<u8>> {
    match data {
        Some(data) => data
            .stack(identifier)
            .into_iter()
            .filter_map(|(_, copy)| copy.read().ok())
            .collect(),
        None => Vec::new(),
    }
}

fn list_server_data(data: Option<&DataPacks>, directory: &str, suffix: &str) -> Vec<Identifier> {
    match data {
        // `DataPacks::list` is `listResources`'s merged view; metadata files are never
        // listed, as `FallbackResourceManager.listResources` keeps them apart.
        Some(data) => data
            .list(directory, suffix)
            .into_iter()
            .filter(|id| !id.path().ends_with(".mcmeta"))
            .collect(),
        None => Vec::new(),
    }
}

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
                self.pack
                    .source
                    .raw_pack_files()
                    .open_resource(path)
                    .map_err(ResourceOpenError::Io)
            }
            PackType::ServerData if self.options.execution_role.is_logical_server() => {
                // Server data reads go strictly through the logical server's published merged,
                // filtered `DataPacks` view (which includes `DataPackFiles` contributions).
                // Before the first publish, after world close, or on a client, there is no
                // published server-data stack, so reads report absence rather than falling back
                // to raw layers.
                open_server_data(
                    ModdingSideOps::side_server_data_packs(self.side_state()),
                    identifier,
                )
            }
            _ => Ok(None),
        }
    }

    /// `ResourceManager.getResourceStack`: every copy of `identifier`, lowest first.
    fn resource_stack(&self, pack_type: PackType, identifier: &Identifier) -> Vec<Vec<u8>> {
        match pack_type {
            PackType::ClientResources if self.options.execution_role.is_client() => {
                let name = format!("assets/{}/{}", identifier.namespace(), identifier.path());
                self.pack
                    .source
                    .stack(&name)
                    .into_iter()
                    .filter_map(|copy| copy.read().ok())
                    .collect()
            }
            PackType::ServerData if self.options.execution_role.is_logical_server() => {
                server_data_stack(
                    ModdingSideOps::side_server_data_packs(self.side_state()),
                    identifier,
                )
            }
            _ => Vec::new(),
        }
    }

    /// `ResourceManager.listResources`: the names under `directory` in every namespace whose
    /// path ends in `suffix`, in `Identifier.compareTo` order (path, then namespace).
    fn list_resources(
        &self,
        pack_type: PackType,
        directory: &str,
        suffix: &str,
    ) -> Vec<Identifier> {
        match pack_type {
            PackType::ClientResources if self.options.execution_role.is_client() => {
                let mut found = BTreeSet::new();
                for namespace in self.pack.source.namespaces("assets") {
                    let root = format!("assets/{namespace}/");
                    let under = match directory {
                        "" => root.clone(),
                        directory => format!("{root}{directory}/"),
                    };
                    found.extend(
                        self.pack
                            .source
                            .list(&under)
                            .iter()
                            .filter_map(|name| name.strip_prefix(&root))
                            .filter(|path| path.ends_with(suffix) && !path.ends_with(".mcmeta"))
                            .filter_map(|path| Identifier::from_parts(&namespace, path).ok()),
                    );
                }
                found.into_iter().collect()
            }
            PackType::ServerData if self.options.execution_role.is_logical_server() => {
                list_server_data(
                    ModdingSideOps::side_server_data_packs(self.side_state()),
                    directory,
                    suffix,
                )
            }
            _ => Vec::new(),
        }
    }
}

impl<'g, G: crate::game::SideGame<'g>> NativeResourceReads<'g> for G {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::function_pack_stack::PackStack;
    use std::collections::BTreeMap;
    use sunrise_assets::resource_source::{Resource, ResourceSource};

    fn id(value: &str) -> Identifier {
        Identifier::parse(value).unwrap()
    }

    #[test]
    fn server_data_reads_report_absent_without_a_published_view() {
        assert!(
            open_server_data(None, &id("demo:machines/widget.json"))
                .unwrap()
                .is_none()
        );
        assert!(server_data_stack(None, &id("demo:machines/widget.json")).is_empty());
        assert!(list_server_data(None, "machines", ".json").is_empty());
        assert!(list_server_data(None, "", "").is_empty());
    }

    #[test]
    fn server_data_reads_use_the_published_view_and_exclude_mcmeta() {
        let builtin = ResourceSource::indexed(BTreeMap::from([
            (
                "data/demo/machines/a.json".into(),
                Resource::bytes(b"builtin".to_vec()),
            ),
            (
                "data/demo/machines/a.json.mcmeta".into(),
                Resource::bytes(b"meta".to_vec()),
            ),
        ]));
        let content = ResourceSource::indexed(BTreeMap::from([(
            "data/demo/machines/a.json".into(),
            Resource::bytes(b"content".to_vec()),
        )]));
        let stack = PackStack::new(&builtin, &content, false, Vec::new(), Vec::new(), &[]);
        let published = stack.data_packs(vec![(
            "machines/demo:widget".into(),
            br#"{"from":"mod"}"#.to_vec(),
        )]);

        let mut bytes = Vec::new();
        open_server_data(Some(&published), &id("demo:machines/widget.json"))
            .unwrap()
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(bytes, br#"{"from":"mod"}"#);
        assert_eq!(
            server_data_stack(Some(&published), &id("demo:machines/a.json")),
            [b"builtin".to_vec(), b"content".to_vec()]
        );
        assert_eq!(
            list_server_data(Some(&published), "machines", ""),
            [id("demo:machines/a.json"), id("demo:machines/widget.json")]
        );
    }
}
