//! A cart an item makes: configured and snapped in no level, then put into one once.
use super::*;
use sunrise_core::nbt::Tag;
use sunrise_sim::store::codec::{BaseCodec as _, EntityBaseCodec};

/// A cart in no level: nothing in the game's stores, sections or trackers knows it.
pub(in crate::game::server_side) struct NewCart {
    base: EntityBase,
    cold: ColdBase,
    cart: Minecart,
    /// The compound the item's data loaded the cart from.
    raw: Option<Tag>,
}

impl NewCart {
    pub(in crate::game::server_side) fn position(&self) -> Vec3 {
        self.base.position()
    }
}

impl crate::game::ServerGame<'_> {
    /// The cart an item makes at `at`: it takes the data of `stack`, then under `minecart_improvements` starts on the rail it is over, turned along it. A cart its item adds bare meets neither.
    pub(in crate::game::server_side) fn create_minecart(
        &self,
        lp: &ServerTurn,
        id: EntityId,
        kind: CartType,
        at: Vec3,
        stack: &ItemStack,
        by_player: bool,
    ) -> NewCart {
        let uuid = sunrise_sim::save::random_uuid();
        let cold = ColdBase::with_random(EntityRandom::own(sunrise_level::random_source::entity()));
        let mut cart = Minecart::new(kind, at);
        let (mut position, mut velocity) = (at, Vec3::ZERO);
        let own = cart.to_nbt((at, Vec3::ZERO), uuid, None, self.items());
        let bare = by_player && kind.placed_bare();
        let op = by_player && self.acting_player_is_op(lp);
        let tag = if bare {
            own.clone()
        } else {
            sunrise_sim::block_entity_item::stack_configured_entity_by(stack, kind.id(), &own, op)
        };
        let mut raw = None;
        if tag != own {
            let mut loaded = cart.clone();
            if let Some((to, motion)) = loaded
                .load(&tag, self.items())
                .filter(|(to, _)| to.is_finite())
            {
                sunrise_gameplay_common::game::minecarts::forget_unreadable_display(
                    &mut loaded,
                    |state| self.state_from_nbt(state).is_some(),
                );
                (cart, position, velocity) = (loaded, to, motion);
                raw = Some(tag);
            } else {
                log::warn!(
                    "Sunrise: {} item data has no readable position; the cart is placed without it",
                    kind.id()
                );
            }
        }
        if !bare && self.minecart_improvements() {
            let pos = self.rail_block(lp, position, true);
            if let Some(rail) = self.rail(lp, Some(id.get()), pos[0], pos[1], pos[2]) {
                position = Self::adjust_to_rails(&mut cart, position, velocity, pos, rail.shape);
            }
        }
        let base = EntityBase::new(id, cart_key(kind), uuid, position, DEFAULT_MAX_AIR);
        let mut parts = (base, cold);
        if let Some(tag) = &mut raw {
            read_loaded_base(tag, position, uuid, &mut parts);
        }
        let (mut base, cold) = parts;
        base.uuid = uuid;
        base.velocity = velocity;
        (base.yaw, base.pitch) = (cart.yaw, cart.pitch);
        base.fall_distance = cart.fall_distance;
        base.fire_ticks = cart.fire_ticks;
        base.flags.set(BaseFlags::ON_GROUND, cart.ground.on_ground);
        NewCart {
            base,
            cold,
            cart,
            raw,
        }
    }

    /// Another cart is in the new cart's box, which refuses the item under `minecart_improvements`.
    pub(super) fn new_cart_blocked(&self, lp: &ServerTurn, new: &NewCart) -> bool {
        let store = &lp.common.lv.store;
        self.minecart_box_blocked(lp, new.cart.bounds_at(new.position()), |other| {
            store.base(other).filter(|base| !base.is_removed())?;
            store.bounds(other)
        })
    }

    /// Puts a created cart into the level.
    pub(in crate::game::server_side) fn admit_created_cart(
        &mut self,
        lp: &mut ServerTurn,
        new: NewCart,
    ) -> EntityKey {
        self.admit_cart_with_raw(lp, new.base, new.cold, new.cart, new.raw)
    }
}

/// The fields every entity loads from `tag`, for a cart that ends up at `position`, and `tag` as the cart keeps it: no riders, its own UUID.
fn read_loaded_base(
    tag: &mut Tag,
    position: Vec3,
    uuid: [i32; 4],
    parts: &mut (EntityBase, ColdBase),
) {
    sunrise_sim::entity_nbt::sanitize_custom_name(tag);
    let Tag::Compound(fields) = tag else {
        unreachable!("a cart loads from a compound only");
    };
    fields.remove_str("Passengers");
    fields.remove_str("sunrise:finalize");
    fields.insert("UUID".into(), Tag::IntArray(uuid.to_vec()));
    let at = position.components().map(|v| Tag::Double(v.to_bits()));
    fields.insert("Pos".into(), Tag::List(at.to_vec()));
    EntityBaseCodec
        .read_base(fields, parts)
        .expect("a compound with a finite position decodes");
}
