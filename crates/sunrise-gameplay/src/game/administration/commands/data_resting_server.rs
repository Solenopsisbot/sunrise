//! `/data merge` into a live end crystal, ender dragon, cushion or ominous item spawner.
use super::super::{R, Target, err};
use crate::game::commands::data::entity_key;
use crate::game::server_side::vehicle_teleport::turn_body;
use crate::game::server_side::{ServerTurn, entity_io::family_known_keys};
use sunrise_core::{
    geometry::Vec3,
    nbt::{Compound, Tag},
};
use sunrise_gameplay_common::game::dragon_common::Crystal;
use sunrise_sim::{
    entity_nbt,
    store::{
        base::{BaseFlags, DEFAULT_MAX_AIR},
        codec::{BASE_KNOWN_KEYS, BaseCodec as _, EntityBaseCodec},
        cold::ColdBase,
    },
};

/// What a save writes back: `fields` without the keys the entity does not read.
fn read_keys(fields: &Compound, own: &[&str]) -> Compound {
    let mut out = Compound::new();
    for (key, value) in fields.iter() {
        let known = key.to_string().ok().is_some_and(|name| {
            let name = name.as_str();
            let read = match name {
                "Passengers" | "Team" => false,
                "data" => matches!(value, Tag::Compound(data) if !data.is_empty()),
                _ => true,
            };
            read && (BASE_KNOWN_KEYS.contains(&name) || own.contains(&name))
        });
        if known {
            out.insert(key.clone(), value.clone());
        }
    }
    out
}

/// `BlockPos.closerThan`: the centres of both blocks lie within `reach`.
fn closer_than(a: [i32; 3], b: [i32; 3], reach: f64) -> bool {
    let d: [f64; 3] = std::array::from_fn(|n| f64::from(a[n]) - f64::from(b[n]));
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < reach * reach
}

impl crate::game::ServerGame<'_> {
    /// Loads `tag` into `t` and returns the compound its raw image takes, or None when `t` is not live.
    pub(super) fn load_resting_entity(
        &mut self,
        lp: &mut ServerTurn,
        t: Target,
        tag: &Tag,
    ) -> R<Tag> {
        let stale = || err("commands.data.merge.failed", &[]);
        let id = super::super::target_id(t).ok_or_else(stale)?;
        let key = entity_key(lp, id).ok_or_else(stale)?;
        let live = *lp.common.lv.store.base(key).ok_or_else(stale)?;
        let mut fields = match tag {
            Tag::Compound(fields) => read_keys(fields, family_known_keys(live.kind)),
            _ => Compound::new(),
        };
        // Without a `Pos` vanilla loads `Vec3.ZERO`.
        if fields.get_str("Pos").is_none() {
            fields.insert("Pos".into(), Tag::List(vec![Tag::Double(0); 3]));
        }
        // Without an `Air` it is full.
        if fields.get_str("Air").is_none() {
            fields.insert("Air".into(), Tag::Short(DEFAULT_MAX_AIR as i16));
        }
        let mut loaded = (live, ColdBase::new());
        EntityBaseCodec
            .read_base(&fields, &mut loaded)
            .map_err(|()| stale())?;
        let (base, at) = (loaded.0, loaded.0.position());
        let rotation = [base.yaw, base.pitch];
        fields.insert("UUID".into(), Tag::IntArray(live.uuid.to_vec()));
        let tag = Tag::Compound(fields);
        let bodies = &mut lp.common.lv.bodies;
        match t {
            Target::Crystal(_) => {
                let c = bodies.crystals.get_mut(key).ok_or_else(stale)?;
                let read = Crystal::from_nbt(&tag, c.time).ok_or_else(stale)?;
                (c.position, c.previous) = (at, at);
                (c.fire, c.fall) = (read.fire, read.fall);
                (c.beam, c.show_bottom) = (read.beam, read.show_bottom);
                c.invulnerable = read.invulnerable;
            }
            Target::Dragon(_) => {
                let d = bodies.dragons.get_mut(key).ok_or_else(stale)?;
                d.load_live(&tag, at, base.velocity, &lp.common.lv.world.item_catalog);
            }
            Target::Cushion(_) => {
                let c = bodies.cushions.get_mut(key).ok_or_else(stale)?;
                let read = entity_nbt::cushion_from_nbt(&tag).ok_or_else(stale)?;
                // `BlockAttachedEntity.readAdditionalSaveData`: a `block_pos` 16 blocks off is not taken.
                let here = [at.x, at.y, at.z].map(|v| v.floor() as i32);
                c.pos = if closer_than(read.pos, here, 16.0) {
                    read.pos
                } else {
                    here
                };
                (c.color, c.custom_name) = (read.color, read.custom_name);
            }
            Target::Spawner(_) => {
                let s = bodies.ominous_spawners.get_mut(key).ok_or_else(stale)?;
                let (item, _, after) = entity_nbt::ominous_item_spawner_from_nbt(
                    &tag,
                    &lp.common.lv.world.item_catalog,
                )
                .ok_or_else(stale)?;
                (s.item, s.spawn_item_after) = (item, after);
                s.raw = Some(Box::new(tag.clone()));
            }
            _ => return Err(stale()),
        }
        turn_body(lp, key, rotation);
        self.write_loaded_base(lp, key, Vec3::new(at.x, at.y, at.z), |live| {
            live.velocity = base.velocity;
            [live.yaw, live.pitch] = rotation;
            live.fall_distance = base.fall_distance;
            live.fire_ticks = base.fire_ticks;
            let on_ground = base.flags.contains(BaseFlags::ON_GROUND);
            live.flags.set(BaseFlags::ON_GROUND, on_ground);
        });
        self.join_saved_team(lp, id, &tag);
        Ok(tag)
    }
}
