//! What a world's saved pack selection and its pack folders say, or why they cannot be read.
use super::DataPack;
use std::{
    fmt,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
};

/// Why a world's packs or its saved selection are not fully known.
#[derive(Debug)]
pub enum PackSelectionError {
    /// A pack folder, or something in it, could not be read.
    Discover { path: PathBuf, source: io::Error },
    /// `datapacks.json` exists but could not be read.
    Read { path: PathBuf, source: io::Error },
    /// `datapacks.json` holds no valid selection.
    Parse {
        path: PathBuf,
        source: serde_json::Error,
    },
}
impl PackSelectionError {
    pub(super) fn discover(path: &Path, source: io::Error) -> Self {
        Self::Discover {
            path: path.to_path_buf(),
            source,
        }
    }
}
impl fmt::Display for PackSelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Discover { path, source } => {
                write!(f, "failed to list packs in {}: {source}", path.display())
            }
            Self::Read { path, source } => {
                write!(f, "failed to read {}: {source}", path.display())
            }
            Self::Parse { path, source } => {
                write!(f, "failed to parse {}: {source}", path.display())
            }
        }
    }
}
impl std::error::Error for PackSelectionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Discover { source, .. } | Self::Read { source, .. } => Some(source),
            Self::Parse { source, .. } => Some(source),
        }
    }
}

/// A discovery that could not read everything: a pack missing from `packs` may still exist.
pub struct IncompleteDiscovery {
    pub packs: Vec<DataPack>,
    pub errors: Vec<PackSelectionError>,
}
impl IncompleteDiscovery {
    /// Logs the errors and returns the packs found, for a caller that saves no selection.
    pub fn warn_and_take_packs(self) -> Vec<DataPack> {
        for error in &self.errors {
            log::warn!("Sunrise: {error}");
        }
        self.packs
    }
}
impl fmt::Debug for IncompleteDiscovery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<&str> = self.packs.iter().map(|pack| pack.id.as_str()).collect();
        f.debug_struct("IncompleteDiscovery")
            .field("packs", &ids)
            .field("errors", &self.errors)
            .finish()
    }
}

/// `packs` when nothing failed, else what was found with the errors.
pub(super) fn discovered(
    packs: Vec<DataPack>,
    errors: Vec<PackSelectionError>,
) -> Result<Vec<DataPack>, IncompleteDiscovery> {
    if errors.is_empty() {
        Ok(packs)
    } else {
        Err(IncompleteDiscovery { packs, errors })
    }
}

/// The paths in `dir`; a missing folder is empty, and every failed read goes to `errors`.
pub(super) fn entries(dir: &Path, errors: &mut Vec<PackSelectionError>) -> Vec<PathBuf> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            errors.push(PackSelectionError::discover(dir, error));
            return Vec::new();
        }
    };
    let mut paths = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => paths.push(entry.path()),
            Err(error) => errors.push(PackSelectionError::discover(dir, error)),
        }
    }
    paths
}

/// A folder pack's `pack.mcmeta`; `None` when it has no such regular file.
pub(super) fn read_metadata(pack: &Path) -> Result<Option<Vec<u8>>, PackSelectionError> {
    let path = pack.join("pack.mcmeta");
    match std::fs::read(&path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::IsADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(PackSelectionError::discover(&path, error)),
    }
}

/// `DataPackConfig`: the pack ids a world enables, lowest priority first, and those it disables.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct SavedSelection {
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
}
impl SavedSelection {
    /// The selection in `<world>/datapacks.json`; empty when the world has no such file.
    pub fn read(world: &Path) -> Result<Self, PackSelectionError> {
        let path = world.join("datapacks.json");
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(source) => return Err(PackSelectionError::Read { path, source }),
        };
        serde_json::from_slice(&bytes).map_err(|source| PackSelectionError::Parse { path, source })
    }
    /// [`Self::read`] for a caller that saves no selection: a failure is logged and selects nothing.
    pub fn read_or_warn(world: &Path) -> Self {
        Self::read(world).unwrap_or_else(|error| {
            log::warn!("Sunrise: {error}; using the default data pack selection");
            Self::default()
        })
    }
    /// Drops the ids whose source was listed and holds no entry of that name. An id that is there
    /// but cannot be loaded now is logged and kept, invalid metadata included: vanilla forgets
    /// that one, and a pack caught half-written would come back enabled.
    pub fn prune_missing(
        &mut self,
        available: &[DataPack],
        world: &Path,
        resources: &Path,
        errors: &[PackSelectionError],
    ) {
        let world_folder = world.join("datapacks");
        let feature_folder = super::feature_folder(resources);
        let keep = |id: &String| {
            if id == "vanilla" || available.iter().any(|pack| &pack.id == id) {
                return true;
            }
            let (folder, name) = match id.strip_prefix("file/") {
                Some(name) => (&world_folder, name),
                None => (&feature_folder, id.as_str()),
            };
            let listed = !errors.iter().any(
                |error| matches!(error, PackSelectionError::Discover { path, .. } if path == folder),
            );
            let entry = folder.join(name);
            let gone = std::fs::symlink_metadata(&entry)
                .is_err_and(|error| error.kind() == ErrorKind::NotFound);
            if listed && gone {
                log::warn!("Sunrise: missing data pack {id}");
                return false;
            }
            log::warn!(
                "Sunrise: data pack {id} at {} cannot be loaded now; its saved selection is kept",
                entry.display()
            );
            true
        };
        self.enabled.retain(keep);
        self.disabled.retain(keep);
    }
    /// The selection to save for `enabled` out of the repository `available`: every other
    /// available pack is disabled (`MinecraftServer.getSelectedPacks`), and the other ids of
    /// `self` keep their list and their place in it.
    pub fn merged<'a>(
        &self,
        available: impl Iterator<Item = &'a str>,
        enabled: &[String],
        vanilla_disabled: bool,
    ) -> Self {
        let mut on = enabled.to_vec();
        weave(&mut on, &self.enabled, |id| id != "vanilla");
        let mut off: Vec<String> = available
            .filter(|id| !on.iter().any(|on| on == id))
            .map(str::to_owned)
            .collect();
        weave(&mut off, &self.disabled, |id| {
            id != "vanilla" && !on.iter().any(|on| on == id)
        });
        off.extend(vanilla_disabled.then(|| "vanilla".to_owned()));
        Self {
            enabled: on,
            disabled: off,
        }
    }
    /// The body of `<world>/datapacks.json`.
    pub fn to_json(&self) -> String {
        serde_json::json!({ "enabled": self.enabled, "disabled": self.disabled }).to_string()
    }
    /// Whether the built-in `vanilla` pack is off (`DataPackConfig` keeps it in `Disabled`).
    pub fn vanilla_disabled(&self) -> bool {
        self.disabled.iter().any(|id| id == "vanilla")
    }
}
/// Inserts the ids of `saved` that `keep` accepts and `list` lacks, each after the closest id
/// before it in `saved` that `list` holds.
fn weave(list: &mut Vec<String>, saved: &[String], keep: impl Fn(&str) -> bool) {
    for (i, id) in saved.iter().enumerate() {
        if list.contains(id) || !keep(id) {
            continue;
        }
        let at = saved[..i]
            .iter()
            .rev()
            .find_map(|before| list.iter().position(|id| id == before))
            .map_or(0, |before| before + 1);
        list.insert(at, id.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datapack::{discover_folder_with, temp_folder};
    use crate::pack_meta::DirectoryValidator;

    #[test]
    fn only_a_missing_pack_folder_is_an_empty_one() {
        let world = temp_folder().unwrap();
        let folder = world.join("datapacks");
        let missing = discover_folder_with(&folder, &DirectoryValidator::default());
        std::fs::write(&folder, "not a folder").unwrap();
        let unreadable = discover_folder_with(&folder, &DirectoryValidator::default());
        std::fs::remove_dir_all(&world).unwrap();
        assert!(missing.unwrap().is_empty());
        let Err(incomplete) = unreadable else {
            panic!("a pack folder that cannot be listed was taken as empty");
        };
        assert!(matches!(
            incomplete.errors.as_slice(),
            [PackSelectionError::Discover { path, .. }] if *path == folder
        ));
    }

    #[test]
    fn only_a_missing_selection_is_an_empty_one() {
        let world = temp_folder().unwrap();
        let missing = SavedSelection::read(&world);
        let file = world.join("datapacks.json");
        let read = |text: &str| {
            std::fs::write(&file, text).unwrap();
            SavedSelection::read(&world)
        };
        let malformed = [r#"{"enabled":["file/a""#, r#"{"enabled":"file/a"}"#].map(read);
        let partial = read(r#"{"disabled":["vanilla"]}"#);
        std::fs::remove_dir_all(&world).unwrap();
        assert_eq!(missing.unwrap(), SavedSelection::default());
        for result in malformed {
            assert!(matches!(
                result,
                Err(PackSelectionError::Parse { path, .. }) if path == file
            ));
        }
        assert!(partial.unwrap().vanilla_disabled());
    }

    #[test]
    fn a_kept_id_stays_in_its_list_and_place() {
        let ids = |ids: &[&str]| -> Vec<String> { ids.iter().map(|id| id.to_string()).collect() };
        let saved = SavedSelection {
            enabled: ids(&["vanilla", "file/a", "file/broken", "file/b"]),
            disabled: ids(&["file/c", "file/half-written"]),
        };
        let available = ["file/a", "file/b", "file/c"];
        let merged = saved.merged(available.into_iter(), &ids(&["file/a", "file/c"]), true);
        assert_eq!(
            merged.enabled,
            ["file/a", "file/broken", "file/b", "file/c"].map(String::from)[..]
        );
        assert_eq!(merged.disabled, ["file/half-written", "vanilla"]);
    }
}
