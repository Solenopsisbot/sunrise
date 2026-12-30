//! Configured spawner NBT, decoded once and held until the spawn pass finishes.
use super::{Tag, entity_nbt};
use crate::game::server_side::lan_entities::{candidate_entity_id, commit_next_entity_id};
use sunrise_core::fast_hash::{FxHashMap, FxHashSet};
use sunrise_gameplay_common::game::general::GeneralEntityRecord;
use sunrise_sim::mobs::{Mob, MobSyncedWork};
use sunrise_sim::store::{base::EntityBase, cold::ColdBase};

pub struct SpawnTree(Vec<Member>);

struct Member {
    node: Node,
    tag: Tag,
    uuid: [i32; 4],
    parent: Option<usize>,
    resident: bool,
}

enum Node {
    Mob(Box<(EntityBase, ColdBase, Mob, MobSyncedWork)>),
    General(usize, GeneralEntityRecord),
}

fn spawn_tags(tag: &Tag) -> impl Iterator<Item = String> + '_ {
    let tags = match tag.get("Tags") {
        Some(Tag::List(tags)) => tags.as_slice(),
        _ => &[],
    };
    tags.iter().filter_map(|tag| match tag {
        Tag::String(s) => Some(s.to_string_lossy()),
        _ => None,
    })
}

impl SpawnTree {
    /// `EntityType.loadPassengersRecursive`: read each supported member before
    /// its descendants. A record that cannot be decoded contributes no branch.
    pub(in crate::game) fn decode(game: &crate::game::ServerGame<'_>, tag: Tag) -> Option<Self> {
        let mut members = Vec::new();
        let mut todo = vec![(None, tag)];
        while let Some((parent, mut tag)) = todo.pop() {
            let Tag::Compound(raw) = &mut tag else {
                continue;
            };
            let riders = raw.remove(&"Passengers".into());
            let Some(kind) = entity_nbt::kind(&tag) else {
                continue;
            };
            let (node, uuid) = if game.res.mob_types().contains_key(&kind) {
                crate::game::ServerGame::normalize_loaded_mob_tags(&mut tag);
                let (random, fresh_uuid) = sunrise_sim::mobs::living_random();
                let uuid = entity_nbt::uuid(&tag).unwrap_or(fresh_uuid);
                let provisional = candidate_entity_id(game.server.next_entity);
                let Some((base, cold, mut mob, mut synced)) =
                    game.decode_loaded_mob(&tag, provisional, uuid, random, true)
                else {
                    continue;
                };
                entity_nbt::read_mob_variants(&mob, &mut synced, &tag, game.world_variants());
                mob.extra.spawn_tags = spawn_tags(&tag).collect();
                (Node::Mob(Box::new((base, cold, mob, synced))), uuid)
            } else if let Some((slot, record)) =
                crate::game::ServerGame::decode_general_spawn_passenger(&tag, &kind)
            {
                let uuid = record.uuid;
                (Node::General(slot, record), uuid)
            } else {
                continue;
            };
            let index = members.len();
            members.push(Member {
                node,
                tag,
                uuid,
                parent,
                resident: false,
            });
            if let Some(Tag::List(riders)) = riders {
                todo.extend(riders.into_iter().rev().map(|rider| (Some(index), rider)));
            }
        }
        (!members.is_empty()).then_some(Self(members))
    }

    pub(in crate::game) fn root_mob(&self) -> Option<(&EntityBase, &Mob, &MobSyncedWork)> {
        match &self.0[0].node {
            Node::Mob(mob) => Some((&mob.0, &mob.2, &mob.3)),
            Node::General(..) => None,
        }
    }

    pub(in crate::game) fn root_mob_mut(
        &mut self,
    ) -> Option<(&mut EntityBase, &mut ColdBase, &mut Mob, &mut MobSyncedWork)> {
        let root = &mut self.0[0];
        match &mut root.node {
            Node::Mob(mob) => {
                let (base, cold, mob, synced) = mob.as_mut();
                Some((base, cold, mob, synced))
            }
            Node::General(..) => None,
        }
    }

    pub(in crate::game::server_side) fn root_uuid(&self) -> [i32; 4] {
        self.0[0].uuid
    }

    /// `ServerLevel.tryAddFreshEntityWithPassengers`: compare the whole tree
    /// to the UUIDs already loaded before this attempt. Then offer every node
    /// in `Entity.getSelfAndPassengers` order to `addEntityUuid`, so only the
    /// first occurrence of an internal duplicate joins the level.
    pub(in crate::game::server_side) fn admit(
        &mut self,
        pending: &mut FxHashSet<[i32; 4]>, // LOOKUP
        loaded: impl Fn([i32; 4]) -> bool,
    ) -> bool {
        if self
            .0
            .iter()
            .any(|member| pending.contains(&member.uuid) || loaded(member.uuid))
        {
            return false;
        }
        for member in &mut self.0 {
            member.resident = pending.insert(member.uuid);
        }
        true
    }

    // Only mobs of the supported passenger families block construction or
    // null-source collision, and only mob types can be spawner roots here.
    pub(in crate::game::server_side) fn resident_mobs(
        &self,
    ) -> impl Iterator<Item = (&EntityBase, &Mob, &MobSyncedWork)> {
        self.0.iter().filter_map(|m| match (&m.node, m.resident) {
            (Node::Mob(mob), true) => Some((&mob.0, &mob.2, &mob.3)),
            _ => None,
        })
    }

    pub(in crate::game) fn install(
        self,
        lp: &mut crate::game::server_side::ServerTurn,
        game: &mut crate::game::ServerGame<'_>,
    ) -> u32 {
        let mut ids = Vec::with_capacity(self.0.len());
        for Member {
            node,
            mut tag,
            uuid,
            parent,
            resident,
        } in self.0
        {
            let mount = parent.and_then(|i| ids[i]);
            let id = match node {
                Node::Mob(boxed) if resident => {
                    let (base, mut cold, mut mob, synced) = *boxed;
                    let id = commit_next_entity_id(&mut game.server.next_entity);
                    mob.attach_mod_parts();
                    let tags = std::mem::take(&mut mob.extra.spawn_tags);
                    apply_spawn_tags(&mut tag, &mut cold, tags);
                    game.install_loaded_mob(
                        lp,
                        id,
                        (base, cold, mob, synced, uuid),
                        tag,
                        mount,
                        false,
                    )
                }
                Node::General(slot, record) if resident => {
                    Some(game.insert_general_row(lp, slot, record, &tag, mount))
                }
                // A refused duplicate is not admitted; its descendants load independently.
                Node::Mob(_) | Node::General(..) => None,
            };
            ids.push(id);
        }
        ids[0].expect("an admitted tree's first member joins the level")
    }
}

impl crate::game::ServerGame<'_> {
    pub(in crate::game) fn install_generated_mobs(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        pack: Vec<sunrise_sim::vanillagen::GeneratedMob>,
    ) {
        let before_pack = self.server.next_entity;
        let mut ids = Vec::new();
        for sunrise_sim::vanillagen::GeneratedMob {
            id: provisional,
            mount,
            body,
            synced,
            uuid,
            tag,
        } in pack
        {
            let mount = mount.and_then(|old| {
                ids.iter()
                    .find_map(|&(provisional, real)| (provisional == old).then_some(real))
            });
            let real = commit_next_entity_id(&mut self.server.next_entity);
            let tag = Tag::Compound(tag);
            let Some((base, cold, _, _)) =
                self.decode_loaded_mob(&tag, real, uuid, body.random.clone(), false)
            else {
                continue;
            };
            let Some(id) = self.install_loaded_mob(
                lp,
                real,
                (base, cold, body, synced, uuid),
                tag,
                mount,
                false,
            ) else {
                continue;
            };
            ids.push((provisional, id));
        }
        self.lan_add_joined_since(lp, before_pack);
    }
}

fn apply_spawn_tags(tag: &mut Tag, cold: &mut ColdBase, tags: Vec<String>) {
    if spawn_tags(tag).eq(tags.iter().cloned()) {
        return;
    }
    let Tag::Compound(raw) = tag else {
        return;
    };
    let key = "Tags".into();
    let original = match raw.remove(&key) {
        Some(Tag::List(tags)) => tags,
        _ => Vec::new(),
    };
    // Retained tags keep the original NBT strings and their UTF-16 units.
    let mut saved = FxHashMap::<_, std::collections::VecDeque<_>>::default(); // LOOKUP
    for entry in original {
        if let Tag::String(ref s) = entry {
            saved
                .entry(s.to_string_lossy())
                .or_default()
                .push_back(entry);
        }
    }
    let updated: Vec<_> = tags
        .into_iter()
        .map(|name| {
            saved
                .get_mut(&name)
                .and_then(|tags| tags.pop_front())
                .unwrap_or_else(|| Tag::String(name.as_str().into()))
        })
        .collect();
    if !updated.is_empty() {
        raw.insert(key, Tag::List(updated));
    }
    sunrise_sim::store::codec::load_tags_fresh(raw, cold);
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunrise_core::nbt::JavaString;

    fn make_record(tags: &[JavaString]) -> (Tag, ColdBase) {
        let mut raw = sunrise_core::nbt::Compound::new();
        if !tags.is_empty() {
            raw.insert(
                "Tags".into(),
                Tag::List(tags.iter().cloned().map(Tag::String).collect()),
            );
        }
        let mut cold = ColdBase::new();
        sunrise_sim::store::codec::load_tags_fresh(&raw, &mut cold);
        (Tag::Compound(raw), cold)
    }

    fn cold_tag_strings(cold: &ColdBase) -> Vec<String> {
        sunrise_sim::store::tags::TagAuthority::encode_in_order(cold.tags())
            .into_iter()
            .map(|s| s.to_string_lossy())
            .collect()
    }

    #[test]
    fn untouched_spawn_tags_preserve_configured_nbt_and_cold_tags() {
        let surrogate = JavaString(vec![u16::from(b'a'), 0xD800]);
        let (mut tag, mut cold) = make_record(&["alpha".into(), surrogate.clone()]);
        let lent: Vec<String> = spawn_tags(&tag).collect();

        apply_spawn_tags(&mut tag, &mut cold, lent);

        assert_eq!(
            tag.get("Tags"),
            Some(&Tag::List(vec![
                Tag::String("alpha".into()),
                Tag::String(surrogate.clone()),
            ]))
        );
        assert_eq!(
            cold_tag_strings(&cold),
            vec!["alpha".to_owned(), surrogate.to_string_lossy()]
        );
    }

    #[test]
    fn listener_tag_add_and_remove_update_nbt_and_cold_while_keeping_retained_utf16() {
        let surrogate = JavaString(vec![u16::from(b'k'), 0xD800]);
        let (mut tag, mut cold) = make_record(&["drop_me".into(), surrogate.clone()]);
        let mut lent: Vec<String> = spawn_tags(&tag).collect();
        lent.retain(|t| t != "drop_me");
        lent.push("added".to_owned());

        apply_spawn_tags(&mut tag, &mut cold, lent);

        assert_eq!(
            tag.get("Tags"),
            Some(&Tag::List(vec![
                Tag::String(surrogate.clone()),
                Tag::String("added".into()),
            ]))
        );
        assert_eq!(
            cold_tag_strings(&cold),
            vec![surrogate.to_string_lossy(), "added".to_owned()]
        );
    }

    #[test]
    fn listener_removing_all_tags_strips_nbt_key_and_clears_cold() {
        let (mut tag, mut cold) = make_record(&["only".into()]);

        apply_spawn_tags(&mut tag, &mut cold, Vec::new());

        assert_eq!(tag.get("Tags"), None);
        assert!(cold_tag_strings(&cold).is_empty());
    }

    #[test]
    fn listener_adding_tag_to_untagged_configured_mob_populates_nbt_and_cold() {
        let (mut tag, mut cold) = make_record(&[]);

        apply_spawn_tags(&mut tag, &mut cold, vec!["fresh".to_owned()]);

        assert_eq!(
            tag.get("Tags"),
            Some(&Tag::List(vec![Tag::String("fresh".into())]))
        );
        assert_eq!(cold_tag_strings(&cold), vec!["fresh".to_owned()]);
    }
}
