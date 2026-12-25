//! What a registration run declared, without installing it: the table `parts::install_input`
//! freezes, built by the same conversion and read through the same fields.

use crate::parts::installation::InstalledInput;

/// Run `f` with no frozen Parts on this thread, putting the caller's installation back on exit
/// or unwind.
///
/// A recording run declares keys, and some declarations refuse once a table is frozen, so a run
/// that installs nothing still has to start from the state startup starts from.
pub fn without_frozen_parts<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(Option<&'static crate::parts::Installed>);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::parts::TEST_PARTS.set(self.0);
        }
    }
    let _restore = Restore(crate::parts::TEST_PARTS.replace(None));
    f()
}

/// The declaration table one run of mods' `Hooks::register` built: the value installation
/// freezes, converted exactly as installation converts it, and never installed.
///
/// Read it with the accessors below, which answer what the mods declared in the order the
/// declaration tables hold it: keys in declaration order, recipe and menu ids sorted, so a test
/// asserts against one stable list.
pub struct RecordedRegistration {
    installed: crate::parts::Installed,
}

impl RecordedRegistration {
    /// Record the declarations a registrar collected. The caller has already run the checks
    /// installation runs, so nothing here can refuse.
    pub fn new(input: InstalledInput) -> Self {
        Self {
            installed: input.into(),
        }
    }

    /// The item keys the mods declared, in declaration order.
    pub fn item_keys(&self) -> Vec<&str> {
        self.keys(&self.installed.registry_keys.items)
    }

    /// The block keys the mods declared, in declaration order.
    pub fn block_keys(&self) -> Vec<&str> {
        self.keys(&self.installed.registry_keys.blocks)
    }

    /// The fluid keys the mods declared, in declaration order.
    pub fn fluid_keys(&self) -> Vec<&str> {
        self.keys(&self.installed.registry_keys.fluids)
    }

    fn keys<'a>(&self, names: &'a sunrise_mod_runtime::registry_keys::Names) -> Vec<&'a str> {
        names
            .entries
            .iter()
            .map(|entry| entry.id.as_str())
            .collect()
    }

    /// The recipe types the mods declared with `register_recipe_type`, sorted.
    pub fn recipe_types(&self) -> Vec<&str> {
        let mut types: Vec<&str> = self
            .installed
            .keys
            .recipe_types
            .keys()
            .map(Box::as_ref)
            .collect();
        types.sort_unstable();
        types
    }

    /// Each recipe serializer the mods registered and the recipe type it names, sorted by
    /// serializer id: `("mymod:crusher_json", "mymod:crusher")`.
    pub fn recipe_serializers(&self) -> Vec<(&str, &str)> {
        let mut serializers: Vec<(&str, &str)> = self
            .installed
            .keys
            .recipe_serializers
            .iter()
            .map(|(id, (_, recipe_type, _))| (id.as_ref(), recipe_type.as_str()))
            .collect();
        serializers.sort_unstable();
        serializers
    }

    /// The mod menu types the mods gave a screen, sorted.
    pub fn menu_types(&self) -> Vec<&str> {
        let mut menus: Vec<&str> = self
            .installed
            .menu_screen_factories
            .keys()
            .map(String::as_str)
            .collect();
        menus.sort_unstable();
        menus
    }

    /// Each data map the mods registered, as `(registry, id)`, sorted.
    pub fn data_maps(&self) -> Vec<(&str, &str)> {
        let mut maps: Vec<(&str, &str)> = self
            .installed
            .data_maps
            .iter()
            .map(|map| (map.registry(), map.id_str()))
            .collect();
        maps.sort_unstable();
        maps
    }
}

impl std::fmt::Debug for RecordedRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordedRegistration")
            .field("item_keys", &self.item_keys())
            .field("block_keys", &self.block_keys())
            .field("fluid_keys", &self.fluid_keys())
            .field("recipe_types", &self.recipe_types())
            .field("recipe_serializers", &self.recipe_serializers())
            .field("menu_types", &self.menu_types())
            .field("data_maps", &self.data_maps())
            .finish()
    }
}
