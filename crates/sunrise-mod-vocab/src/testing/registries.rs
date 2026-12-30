//! The registries fake: item reports, tags, item slots, content menu types, and loaded mods.
use crate::{ItemStack, MenuKey, Tag};
use std::collections::{BTreeMap, HashMap, HashSet};

type TagBindings<K> = Vec<(crate::TagKey<K>, Vec<K>)>;

// no wire: in-process testing harness state, not a mod boundary payload.
/// Fake registries: item components and tags, item slots, content menu types, and loaded mods.
/// Reverse tag-name lists follow each tag's first binding order for deterministic test results.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct FakeRegistries {
    components: HashMap<(String, String), Tag>,
    containers: HashMap<String, usize>,
    menus: BTreeMap<String, usize>,
    menu_keys: Vec<MenuKey>,
    loaded: HashSet<String>,
    fluid_sounds: HashMap<String, (&'static str, &'static str)>,
    fluid_buckets: HashMap<String, String>,
    item_tag_members: TagBindings<crate::ItemKey>,
    block_tag_members: TagBindings<crate::BlockKey>,
    fluid_tag_members: TagBindings<crate::FluidKey>,
    entity_type_tag_members: TagBindings<crate::EntityTypeKey>,
}

impl FakeRegistries {
    fn tag_key(tag: &str) -> crate::TagKey {
        let id = crate::Identifier::parse(tag)
            .unwrap_or_else(|error| panic!("invalid fake tag id {tag:?}: {error}"));
        crate::world::tags::tag_key(&id)
            .unwrap_or_else(|| panic!("could not resolve fake tag id {tag:?}"))
    }

    fn tag_members<K>(
        tag: &str,
        registry: &str,
        members: &[&str],
        mut resolve: impl FnMut(&str) -> Option<K>,
    ) -> Vec<K> {
        members
            .iter()
            .map(|id| {
                resolve(id).unwrap_or_else(|| {
                    panic!(
                        "fake {registry} tag {tag:?} has unresolved member {id:?}; resolve it on the fake before binding the tag"
                    )
                })
            })
            .collect()
    }

    fn tag_names<K: PartialEq>(
        &self,
        bindings: &TagBindings<K>,
        member: K,
    ) -> Vec<crate::Identifier> {
        bindings
            .iter()
            .filter_map(|(tag, members)| {
                if members.contains(&member) {
                    crate::Tags::name(self, (*tag).untyped())
                } else {
                    None
                }
            })
            .collect()
    }

    fn all_tag_names<K>(&self, bindings: &TagBindings<K>) -> Vec<crate::Identifier> {
        bindings
            .iter()
            .filter_map(|(tag, _)| crate::Tags::name(self, (*tag).untyped()))
            .collect()
    }

    fn bind_tag<K>(bindings: &mut TagBindings<K>, tag: crate::TagKey<K>, members: Vec<K>) {
        for (bound_tag, bound_members) in bindings.iter_mut() {
            if *bound_tag == tag {
                *bound_members = members;
                return;
            }
        }
        bindings.push((tag, members));
    }

    fn tag_members_for<K: Clone>(
        bindings: &TagBindings<K>,
        tag: crate::TagKey<K>,
        loaded: bool,
    ) -> crate::TagMembers<K> {
        if !loaded {
            return crate::TagMembers::Unavailable;
        }
        bindings
            .iter()
            .find_map(|(bound_tag, members)| {
                if *bound_tag == tag {
                    Some(members.clone())
                } else {
                    None
                }
            })
            .map_or(crate::TagMembers::Missing, crate::TagMembers::Members)
    }

    /// Complete the current load's item table before creating stacks. Call once after part
    /// registration, with every fake item id. Without registered parts, starts an empty load.
    pub fn resolve_items(
        &mut self,
        ids: impl IntoIterator<Item = crate::Identifier>,
    ) -> Result<(), Vec<super::ItemKeyError>> {
        if crate::parts::installed().is_none() {
            crate::parts::install_input(
                crate::__private::parts_installation::InstalledInput::default(),
            );
        }
        let ids: Vec<_> = ids.into_iter().map(|id| id.to_string()).collect();
        crate::content::registry_keys::resolve_items(ids.iter().map(String::as_str))
    }

    /// Bind item tag `tag` to these resolved fake item ids, in the given order.
    /// Every member must already be present in this fake's completed item table.
    pub fn item_tag(&mut self, tag: &str, members: &[&str]) -> &mut Self {
        let key: crate::TagKey<crate::ItemKey> = Self::tag_key(tag).typed();
        let members = Self::tag_members(
            tag,
            "item",
            members,
            crate::content::registry_keys::item_key,
        );
        Self::bind_tag(&mut self.item_tag_members, key, members);
        self
    }

    /// Complete the current load's block table with `ids` and every block key the registered
    /// parts requested, so `host.block_key` and block tags work. Each block has one state and no
    /// properties. A completed table is frozen: calling again succeeds only for blocks it has.
    pub fn resolve_blocks<'a>(
        &mut self,
        ids: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), Vec<String>> {
        use crate::content::registry_keys;
        use sunrise_mod_runtime::block_definitions::BlockDefinition;

        if crate::parts::installed().is_none() {
            crate::parts::install_input(
                crate::__private::parts_installation::InstalledInput::default(),
            );
        }
        let mut ids: Vec<_> = ids.into_iter().collect();
        let frozen = registry_keys::block_definitions().is_some();
        let errors: Vec<_> = ids
            .iter()
            .filter_map(|id| {
                if let Err(error) = crate::Identifier::parse(id) {
                    Some(format!("invalid fake block id {id:?}: {error}"))
                } else if frozen && registry_keys::block_key(id).is_none() {
                    Some(format!(
                        "fake block {id:?} was not declared before the block table was completed; pass every block to one `resolve_blocks` call first"
                    ))
                } else {
                    None
                }
            })
            .collect();
        if !errors.is_empty() {
            return Err(errors);
        }
        if frozen {
            return Ok(());
        }
        ids.extend(
            crate::parts::requested_keys()
                .blocks
                .entries
                .iter()
                .map(|entry| entry.id.as_str()),
        );
        registry_keys::resolve_block_keys(ids, |_| {
            BlockDefinition::new(&[&BTreeMap::new()], 0).map_err(|error| format!("{error:?}"))
        })
    }

    /// Bind block tag `tag` to these fake block ids, in the given order. When no block table is
    /// complete yet, this completes it with `members`; a test that tags or reads other blocks too
    /// calls [`Self::resolve_blocks`] with all of them first.
    pub fn block_tag(&mut self, tag: &str, members: &[&str]) -> &mut Self {
        self.resolve_blocks(members.iter().copied())
            .unwrap_or_else(|errors| panic!("fake block tag {tag:?}: {}", errors.join("; ")));
        let key: crate::TagKey<crate::BlockKey> = Self::tag_key(tag).typed();
        let members = Self::tag_members(
            tag,
            "block",
            members,
            crate::content::registry_keys::block_key,
        );
        Self::bind_tag(&mut self.block_tag_members, key, members);
        self
    }

    /// Bind fluid tag `tag` to these resolved fake fluid ids, in the given order.
    /// Every member must already be present in this fake's completed fluid table.
    pub fn fluid_tag(&mut self, tag: &str, members: &[&str]) -> &mut Self {
        let key: crate::TagKey<crate::FluidKey> = Self::tag_key(tag).typed();
        let members = Self::tag_members(
            tag,
            "fluid",
            members,
            crate::content::registry_keys::fluid_key,
        );
        Self::bind_tag(&mut self.fluid_tag_members, key, members);
        self
    }

    /// Bind entity type tag `tag` to these resolved fake entity type ids, in the given order.
    /// Every member must already be present in this fake's completed entity type table.
    pub fn entity_type_tag(&mut self, tag: &str, members: &[&str]) -> &mut Self {
        let key: crate::TagKey<crate::EntityTypeKey> = Self::tag_key(tag).typed();
        let members = Self::tag_members(
            tag,
            "entity type",
            members,
            crate::content::registry_keys::resolved_entity_type_key,
        );
        Self::bind_tag(&mut self.entity_type_tag_members, key, members);
        self
    }

    /// Complete the current load's fluid table with `ids`, as the game does once the fluid
    /// registry loads, so `host.fluid_key` and stacks of them work.
    pub fn resolve_fluids<'a>(
        &mut self,
        ids: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), Vec<crate::UnknownFluid>> {
        if crate::parts::installed().is_none() {
            crate::parts::install_input(
                crate::__private::parts_installation::InstalledInput::default(),
            );
        }
        let ids: Vec<_> = ids.into_iter().collect();
        crate::content::registry_keys::resolve_fluids(&ids, &[])
    }
    pub(super) fn resolved_item_id(key: crate::ItemKey) -> Option<&'static str> {
        crate::parts::installed()?.resolved_items.get()?.id(key.0)
    }

    /// Gives item `item` the default `component` `value`, as its item report would.
    pub fn item_component(&mut self, item: &str, component: &str, value: Tag) -> &mut Self {
        self.components
            .insert((item.to_owned(), component.to_owned()), value);
        self
    }
    /// Gives item `item` `slots` slots of the game's own, as `item_container` answers for a
    /// mod's backpack; they read empty.
    pub fn item_slots(&mut self, item: &str, slots: usize) -> &mut Self {
        self.containers.insert(item.to_owned(), slots);
        self
    }
    /// Declares content menu type `id` with `data_slots` on this fake and returns its `MenuKey`.
    pub fn menu_type(&mut self, id: &str, data_slots: usize) -> Result<MenuKey, Vec<String>> {
        if crate::parts::installed().is_none() {
            crate::parts::install_input(
                crate::__private::parts_installation::InstalledInput::default(),
            );
        }
        let (key, canonical) = crate::content::registry_keys::intern_menu(id)?;
        if !self.menus.contains_key(&canonical) {
            self.menu_keys.push(key);
        }
        self.menus.insert(canonical, data_slots);
        Ok(key)
    }
    /// The menu keys this fake declared, in declaration order.
    pub(super) fn menu_keys(&self) -> Vec<MenuKey> {
        self.menu_keys.clone()
    }
    /// The data slots the fake's menu type `id` declares, if a test declared it.
    pub(super) fn menu_data_slots(&self, id: &str) -> Option<usize> {
        self.menus.get(id).copied()
    }
    /// Gives fluid `fluid` the sounds a bucket plays as it fills with it (`pickup`) and empties
    /// it (`empty`), as [`FluidKey::pickup_sound`](crate::FluidKey::pickup_sound) and
    /// [`FluidKey::empty_sound`](crate::FluidKey::empty_sound) answer; a fluid not given any has
    /// none, as a tank-only fluid has none in the game.
    pub fn fluid_sounds(
        &mut self,
        fluid: &str,
        pickup: &'static str,
        empty: &'static str,
    ) -> &mut Self {
        self.fluid_sounds.insert(fluid.to_owned(), (pickup, empty));
        self
    }
    /// Gives fluid `fluid` the bucket `item` the game registers for it, as `fluid_bucket`
    /// answers and `bucket_fluid` answers back; a fluid not given one has none.
    pub fn fluid_bucket(&mut self, fluid: &str, item: &str) -> &mut Self {
        self.fluid_buckets.insert(fluid.to_owned(), item.to_owned());
        self
    }
    /// Marks mod `id` as loaded.
    pub fn loaded(&mut self, id: &str) -> &mut Self {
        self.loaded.insert(id.to_owned());
        self
    }

    /// Item `item`'s default `component`. Every item's report has `minecraft:max_stack_size`,
    /// 64 unless given.
    pub(super) fn default_component(&self, item: &str, component: &str) -> Option<Tag> {
        let given = self
            .components
            .get(&(item.to_owned(), component.to_owned()))
            .cloned();
        given.or_else(|| (component == "minecraft:max_stack_size").then_some(Tag::Int(64)))
    }
    /// How many of item `item` one stack holds.
    pub(super) fn max_stack_size(&self, item: &str) -> u32 {
        match self.default_component(item, "minecraft:max_stack_size") {
            Some(Tag::Int(size)) => u32::try_from(size).unwrap_or(0),
            _ => 64,
        }
    }
    /// The slots `stack` holds, when its item has any.
    pub(super) fn container_slots(&self, stack: &ItemStack) -> Option<Vec<Option<ItemStack>>> {
        self.containers
            .get(Self::resolved_item_id(stack.item())?)
            .map(|&slots| vec![None; slots])
    }
    /// The sound a bucket plays filling with `fluid` (`pickup`) or emptying it, if given.
    pub(super) fn fluid_sound(&self, fluid: crate::FluidKey, pickup: bool) -> Option<&'static str> {
        self.fluid_sound_named(crate::content::registry_keys::fluid_id(fluid)?, pickup)
    }
    /// [`Self::fluid_sound`] for the fluid's registered name, as a queued effect keeps it.
    pub(super) fn fluid_sound_named(&self, fluid: &str, pickup: bool) -> Option<&'static str> {
        let (fill, empty) = self.fluid_sounds.get(fluid)?;
        Some(if pickup { fill } else { empty })
    }
    /// The bucket `fluid` was given, resolved.
    pub(super) fn bucket_of(&self, fluid: crate::FluidKey) -> Option<crate::ItemKey> {
        let id = crate::content::registry_keys::fluid_id(fluid)?;
        crate::content::registry_keys::item_key(self.fluid_buckets.get(id)?)
    }
    /// The fluid whose bucket `bucket` was given as, resolved.
    pub(super) fn fluid_of(&self, bucket: crate::ItemKey) -> Option<crate::FluidKey> {
        let item = crate::content::registry_keys::item_id(bucket)?;
        let (fluid, _) = self
            .fluid_buckets
            .iter()
            .find(|(_, known)| *known == item)?;
        crate::content::registry_keys::fluid_key(fluid)
    }
    pub(super) fn is_loaded(&self, id: &str) -> bool {
        self.loaded.contains(id)
    }
}

// A fake has an authoritative tag registry for the registry tables it has resolved.
impl crate::Tags for FakeRegistries {
    fn key(&self, id: &crate::Identifier) -> Option<crate::TagKey> {
        crate::world::tags::tag_key(id)
    }
    fn is_in_tag(&self, item: crate::ItemKey, tag: crate::TagKey<crate::ItemKey>) -> Option<bool> {
        Self::resolved_item_id(item)?;
        Some(
            self.item_tag_members
                .iter()
                .any(|(bound_tag, members)| *bound_tag == tag && members.contains(&item)),
        )
    }
    fn item_tags(&self, item: crate::ItemKey) -> Option<Vec<crate::Identifier>> {
        Self::resolved_item_id(item)?;
        Some(self.tag_names(&self.item_tag_members, item))
    }
    fn item_tag_names(&self) -> Option<Vec<crate::Identifier>> {
        crate::parts::installed()?.resolved_items.get()?;
        Some(self.all_tag_names(&self.item_tag_members))
    }
    fn block_in_tag(
        &self,
        block: crate::BlockKey,
        tag: crate::TagKey<crate::BlockKey>,
    ) -> Option<bool> {
        crate::parts::installed()?
            .resolved_blocks
            .get()?
            .names
            .id(block.0)?;
        Some(
            self.block_tag_members
                .iter()
                .any(|(bound_tag, members)| *bound_tag == tag && members.contains(&block)),
        )
    }
    fn block_tags(&self, block: crate::BlockKey) -> Option<Vec<crate::Identifier>> {
        crate::parts::installed()?
            .resolved_blocks
            .get()?
            .names
            .id(block.0)?;
        Some(self.tag_names(&self.block_tag_members, block))
    }
    fn fluid_in_tag(
        &self,
        fluid: crate::FluidKey,
        tag: crate::TagKey<crate::FluidKey>,
    ) -> Option<bool> {
        crate::parts::resolved_fluids().get()?.id(fluid.0)?;
        Some(
            self.fluid_tag_members
                .iter()
                .any(|(bound_tag, members)| *bound_tag == tag && members.contains(&fluid)),
        )
    }
    fn fluid_tags(&self, fluid: crate::FluidKey) -> Option<Vec<crate::Identifier>> {
        crate::parts::resolved_fluids().get()?.id(fluid.0)?;
        Some(self.tag_names(&self.fluid_tag_members, fluid))
    }
    fn items(&self, tag: crate::TagKey<crate::ItemKey>) -> crate::TagMembers<crate::ItemKey> {
        let loaded = crate::parts::installed()
            .and_then(|parts| parts.resolved_items.get())
            .is_some();
        Self::tag_members_for(&self.item_tag_members, tag, loaded)
    }
    fn fluids(&self, tag: crate::TagKey<crate::FluidKey>) -> crate::TagMembers<crate::FluidKey> {
        Self::tag_members_for(
            &self.fluid_tag_members,
            tag,
            crate::parts::resolved_fluids().get().is_some(),
        )
    }
    fn blocks(&self, tag: crate::TagKey<crate::BlockKey>) -> crate::TagMembers<crate::BlockKey> {
        let loaded = crate::parts::installed()
            .and_then(|parts| parts.resolved_blocks.get())
            .is_some();
        Self::tag_members_for(&self.block_tag_members, tag, loaded)
    }
    fn entity_types(
        &self,
        tag: crate::TagKey<crate::EntityTypeKey>,
    ) -> crate::TagMembers<crate::EntityTypeKey> {
        Self::tag_members_for(
            &self.entity_type_tag_members,
            tag,
            crate::content::registry_keys::resolved_entity_types()
                .get()
                .is_some(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::FakeRegistries;
    use crate::{Identifier, ItemKey, TagMembers, Tags};

    fn identifier(id: &str) -> Identifier {
        Identifier::parse(id).unwrap()
    }

    #[test]
    fn fake_item_tags_preserve_order_and_report_membership() {
        let mut fake = FakeRegistries::default();
        fake.resolve_items(
            ["test:first", "test:second", "test:outside"]
                .into_iter()
                .map(identifier),
        )
        .unwrap();

        let first = crate::content::registry_keys::item_key("test:first").unwrap();
        let second = crate::content::registry_keys::item_key("test:second").unwrap();
        let outside = crate::content::registry_keys::item_key("test:outside").unwrap();
        fake.item_tag("test:ordered", &["test:second", "test:first"]);
        fake.item_tag("test:empty", &[]);
        fake.item_tag("test:later", &["test:first"]);

        let ordered = fake
            .key(&identifier("test:ordered"))
            .unwrap()
            .typed::<ItemKey>();
        let empty = fake
            .key(&identifier("test:empty"))
            .unwrap()
            .typed::<ItemKey>();
        let unbound = fake
            .key(&identifier("test:unbound"))
            .unwrap()
            .typed::<ItemKey>();
        assert_eq!(
            fake.items(ordered),
            TagMembers::Members(vec![second, first])
        );
        assert_eq!(fake.items(empty), TagMembers::Members(Vec::new()));
        assert_eq!(fake.is_in_tag(first, ordered), Some(true));
        assert_eq!(fake.is_in_tag(outside, ordered), Some(false));
        assert_eq!(
            fake.item_tags(first),
            Some(vec![identifier("test:ordered"), identifier("test:later")])
        );
        assert_eq!(
            fake.item_tag_names(),
            Some(vec![
                identifier("test:ordered"),
                identifier("test:empty"),
                identifier("test:later")
            ])
        );
        assert_eq!(fake.items(unbound), TagMembers::Missing);
        assert_eq!(fake.is_in_tag(outside, unbound), Some(false));
    }

    #[test]
    #[should_panic(expected = "test:unresolved")]
    fn fake_item_tags_reject_unresolved_members_by_id() {
        let mut fake = FakeRegistries::default();
        fake.resolve_items([identifier("test:known")]).unwrap();
        fake.item_tag("test:bad", &["test:unresolved"]);
    }

    #[test]
    fn fake_fluid_tags_preserve_order_and_report_membership() {
        let mut fake = FakeRegistries::default();
        fake.resolve_fluids(["test:water", "test:lava", "test:outside"])
            .unwrap();

        let water = crate::content::registry_keys::fluid_key("test:water").unwrap();
        let lava = crate::content::registry_keys::fluid_key("test:lava").unwrap();
        let outside = crate::content::registry_keys::fluid_key("test:outside").unwrap();
        fake.fluid_tag("test:liquids", &["test:lava", "test:water"]);
        fake.fluid_tag("test:water_like", &["test:water"]);

        let liquids = fake
            .key(&identifier("test:liquids"))
            .unwrap()
            .typed::<crate::FluidKey>();
        let unbound = fake
            .key(&identifier("test:unbound"))
            .unwrap()
            .typed::<crate::FluidKey>();
        assert_eq!(fake.fluids(liquids), TagMembers::Members(vec![lava, water]));
        assert_eq!(fake.fluid_in_tag(water, liquids), Some(true));
        assert_eq!(fake.fluid_in_tag(outside, liquids), Some(false));
        assert_eq!(
            fake.fluid_tags(water),
            Some(vec![
                identifier("test:liquids"),
                identifier("test:water_like")
            ])
        );
        assert_eq!(fake.fluids(unbound), TagMembers::Missing);
    }

    #[test]
    fn fake_block_tags_preserve_order_and_report_membership() {
        let mut fake = FakeRegistries::default();
        fake.resolve_blocks(["test:first", "test:second", "test:outside"])
            .unwrap();

        let first = crate::content::registry_keys::block_key("test:first").unwrap();
        let second = crate::content::registry_keys::block_key("test:second").unwrap();
        let outside = crate::content::registry_keys::block_key("test:outside").unwrap();
        fake.block_tag("test:ordered", &["test:second", "test:first"]);
        fake.block_tag("test:later", &["test:first"]);

        let ordered = fake
            .key(&identifier("test:ordered"))
            .unwrap()
            .typed::<crate::BlockKey>();
        let unbound = fake
            .key(&identifier("test:unbound"))
            .unwrap()
            .typed::<crate::BlockKey>();
        assert_eq!(
            fake.blocks(ordered),
            TagMembers::Members(vec![second, first])
        );
        assert_eq!(fake.block_in_tag(first, ordered), Some(true));
        assert_eq!(fake.block_in_tag(outside, ordered), Some(false));
        assert_eq!(
            fake.block_tags(first),
            Some(vec![identifier("test:ordered"), identifier("test:later")])
        );
        assert_eq!(fake.blocks(unbound), TagMembers::Missing);
    }

    #[test]
    fn fake_block_tag_completes_an_unresolved_block_table() {
        let mut fake = FakeRegistries::default();
        fake.block_tag("test:auto", &["test:second", "test:first"]);

        let key = |id| crate::content::registry_keys::block_key(id).unwrap();
        let tag = fake
            .key(&identifier("test:auto"))
            .unwrap()
            .typed::<crate::BlockKey>();
        assert_eq!(
            fake.blocks(tag),
            TagMembers::Members(vec![key("test:second"), key("test:first")])
        );
        // The completed table serves later tags of its blocks and names a block it lacks.
        fake.block_tag("test:later", &["test:first"]);
        assert_eq!(
            fake.block_tags(key("test:first")),
            Some(vec![identifier("test:auto"), identifier("test:later")])
        );
        let errors = fake
            .resolve_blocks(["test:first", "test:late"])
            .unwrap_err();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("test:late"), "{errors:?}");
        assert!(fake.resolve_blocks(["not an id"]).is_err());
    }

    #[test]
    fn fake_entity_type_tags_preserve_order() {
        let mut host = crate::testing::FakeHost::new();
        host.resolve_entity_types().unwrap();
        let mut fake = host.registries;
        let zombie =
            crate::content::registry_keys::resolved_entity_type_key("minecraft:zombie").unwrap();
        let player =
            crate::content::registry_keys::resolved_entity_type_key("minecraft:player").unwrap();
        fake.entity_type_tag("test:living", &["minecraft:player", "minecraft:zombie"]);

        let living = fake
            .key(&identifier("test:living"))
            .unwrap()
            .typed::<crate::EntityTypeKey>();
        let unbound = fake
            .key(&identifier("test:unbound"))
            .unwrap()
            .typed::<crate::EntityTypeKey>();
        assert_eq!(
            fake.entity_types(living),
            TagMembers::Members(vec![player, zombie])
        );
        assert_eq!(fake.entity_types(unbound), TagMembers::Missing);
    }
}
