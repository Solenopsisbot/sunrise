//! Outer living damage dispatch, cooldown writes and post-hit service ordering.
use crate::living_damage::{DamageContainer, Reduction, STAT_LIMIT, stat_amount};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HurtTag {
    Fire,
    Freezing,
    DamagesHelmet,
    BypassesCooldown,
    NoImpact,
    NoKnockback,
}
#[derive(Clone, Debug)]
pub struct HurtState<S> {
    pub no_action_time: i32,
    pub cooldown: i32,
    pub last_hurt: f32,
    pub hurt_duration: i32,
    pub hurt_time: i32,
    pub last_source: Option<S>,
    pub last_stamp: i64,
}
/// One invocation retains the same incoming source and server level. Services
/// receive live state so reentrant callbacks preserve native write ordering.
pub trait HurtWorld {
    type Error;
    type Source: Copy;
    type UseItem: Copy;
    type Blocking: Copy;
    type Sound: Copy;
    fn source(&self) -> Self::Source;
    fn is_server_player(&self) -> bool;
    fn invulnerable(&mut self, s: &mut HurtState<Self::Source>) -> Result<bool, Self::Error>;
    fn dead_or_dying(&mut self, s: &mut HurtState<Self::Source>) -> Result<bool, Self::Error>;
    fn tag(&mut self, s: &mut HurtState<Self::Source>, tag: HurtTag) -> Result<bool, Self::Error>;
    fn fire_resistance(&mut self, s: &mut HurtState<Self::Source>) -> Result<bool, Self::Error>;
    /// The hit once the guards above passed (`LivingIncomingDamageEvent`): it may change the
    /// container's new damage and post-attack invulnerability ticks, and true refuses the
    /// hit. The default does nothing.
    fn hurt_start(
        &mut self,
        _s: &mut HurtState<Self::Source>,
        _container: &mut DamageContainer,
    ) -> Result<bool, Self::Error> {
        Ok(false)
    }
    fn sleeping(&mut self, s: &mut HurtState<Self::Source>) -> Result<bool, Self::Error>;
    fn stop_sleeping(&mut self, s: &mut HurtState<Self::Source>) -> Result<(), Self::Error>;
    fn use_item(&mut self, s: &mut HurtState<Self::Source>) -> Result<Self::UseItem, Self::Error>;
    fn apply_blocking(
        &mut self,
        s: &mut HurtState<Self::Source>,
        damage: f32,
    ) -> Result<f32, Self::Error>;
    fn freeze_hurts_extra(&mut self, s: &mut HurtState<Self::Source>) -> Result<bool, Self::Error>;
    fn helmet_empty(&mut self, s: &mut HurtState<Self::Source>) -> Result<bool, Self::Error>;
    fn hurt_helmet(
        &mut self,
        s: &mut HurtState<Self::Source>,
        damage: f32,
    ) -> Result<(), Self::Error>;
    /// `actuallyHurt` of `damage`, the hit's sequence in `container`.
    fn actually_hurt(
        &mut self,
        s: &mut HurtState<Self::Source>,
        container: &mut DamageContainer,
        damage: f32,
    ) -> Result<(), Self::Error>;
    fn resolve_mob(&mut self, s: &mut HurtState<Self::Source>) -> Result<(), Self::Error>;
    fn resolve_player(&mut self, s: &mut HurtState<Self::Source>) -> Result<(), Self::Error>;
    fn blocking_component(&mut self, item: Self::UseItem) -> Option<Self::Blocking>;
    fn on_blocked(
        &mut self,
        s: &mut HurtState<Self::Source>,
        block: Self::Blocking,
    ) -> Result<(), Self::Error>;
    fn broadcast_damage(&mut self, s: &mut HurtState<Self::Source>) -> Result<(), Self::Error>;
    fn mark_hurt(&mut self, s: &mut HurtState<Self::Source>) -> Result<(), Self::Error>;
    fn knockback(
        &mut self,
        s: &mut HurtState<Self::Source>,
        damage: f32,
        blocked: bool,
    ) -> Result<(), Self::Error>;
    fn death_protection(&mut self, s: &mut HurtState<Self::Source>) -> Result<bool, Self::Error>;
    fn death_sound(&mut self, s: &mut HurtState<Self::Source>) -> Result<Self::Sound, Self::Error>;
    fn make_sound(
        &mut self,
        s: &mut HurtState<Self::Source>,
        sound: Self::Sound,
    ) -> Result<(), Self::Error>;
    fn secondary_sound(&mut self, s: &mut HurtState<Self::Source>) -> Result<(), Self::Error>;
    fn die(&mut self, s: &mut HurtState<Self::Source>) -> Result<(), Self::Error>;
    fn hurt_sound(&mut self, s: &mut HurtState<Self::Source>) -> Result<(), Self::Error>;
    fn game_time(&mut self, s: &mut HurtState<Self::Source>) -> Result<i64, Self::Error>;
    fn effects_on_hurt(
        &mut self,
        s: &mut HurtState<Self::Source>,
        damage: f32,
    ) -> Result<(), Self::Error>;
    fn player_hurt_criterion(
        &mut self,
        s: &mut HurtState<Self::Source>,
        original: f32,
        damage: f32,
        blocked: bool,
    ) -> Result<(), Self::Error>;
    fn award_blocked(
        &mut self,
        s: &mut HurtState<Self::Source>,
        amount: i32,
    ) -> Result<(), Self::Error>;
    /// Looks up the attacker, then dispatches its criterion if a server player.
    fn attacker_criterion(
        &mut self,
        s: &mut HurtState<Self::Source>,
        original: f32,
        damage: f32,
        blocked: bool,
    ) -> Result<(), Self::Error>;
    /// `LivingDamageEvent.Post`, the last thing `hurtServer` does for a hit that passed the
    /// incoming-damage check and the cooldown: after `die`, the hurt sounds and the criteria.
    /// `container` carries the final values; its health damage is 0 when none was taken. The
    /// default does nothing.
    fn damage_post(
        &mut self,
        _s: &mut HurtState<Self::Source>,
        _container: DamageContainer,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}
/// A hit stopped where `hurtServer` calls `hurtHelmet`: what its guards, the incoming damage
/// and the block left. It owns no borrow, so a caller can wear the helmet on a world
/// [`hurt_until_helmet`] could not reach, then resume with [`hurt_after_helmet`], which runs
/// none of that again.
#[derive(Debug)]
pub struct PendingHurt<U> {
    pub(crate) container: DamageContainer,
    damage: f32,
    original: f32,
    item: U,
    blocked_amount: f32,
    helmet: bool,
}
impl<U> PendingHurt<U> {
    /// What `hurtHelmet` is given, if the source damages a helmet and one is worn.
    pub fn helmet_damage(&self) -> Option<f32> {
        self.helmet.then_some(self.damage)
    }
    /// The damage sequence: the durability the raised blocking item lost.
    #[doc(hidden)]
    pub fn record_shield_damage(&mut self, durability: f32) {
        self.container.record_shield_damage(durability);
    }
}
pub fn hurt_server<W: HurtWorld>(
    s: &mut HurtState<W::Source>,
    w: &mut W,
    damage: f32,
) -> Result<bool, W::Error> {
    let hit = hurt_until_helmet(s, w, damage)?;
    hurt_from_helmet(s, w, hit)
}
/// The rest of a hit [`hurt_until_helmet`] left, with `w` wearing the helmet; false for one it
/// refused.
pub fn hurt_from_helmet<W: HurtWorld>(
    s: &mut HurtState<W::Source>,
    w: &mut W,
    hit: Option<PendingHurt<W::UseItem>>,
) -> Result<bool, W::Error> {
    let Some(hit) = hit else {
        return Ok(false);
    };
    if let Some(damage) = hit.helmet_damage() {
        w.hurt_helmet(s, damage)?;
    }
    hurt_after_helmet(s, w, hit)
}
/// `hurtServer` up to `hurtHelmet`; none for a hit refused on the way.
pub fn hurt_until_helmet<W: HurtWorld>(
    s: &mut HurtState<W::Source>,
    w: &mut W,
    mut damage: f32,
) -> Result<Option<PendingHurt<W::UseItem>>, W::Error> {
    if w.invulnerable(s)? || w.dead_or_dying(s)? {
        return Ok(None);
    }
    if w.tag(s, HurtTag::Fire)? && w.fire_resistance(s)? {
        return Ok(None);
    }
    let mut container = DamageContainer::new(damage);
    if w.hurt_start(s, &mut container)? {
        return Ok(None);
    }
    damage = container.new_damage();
    if w.sleeping(s)? {
        w.stop_sleeping(s)?;
    }
    s.no_action_time = 0;
    if damage < 0.0 {
        damage = 0.0;
    }
    container.record_new_damage(damage);
    let original = damage;
    let item = w.use_item(s)?;
    let blocked_amount = w.apply_blocking(s, damage)?;
    damage -= blocked_amount;
    container.record_block(blocked_amount);
    container.record_new_damage(damage);
    if w.tag(s, HurtTag::Freezing)? && w.freeze_hurts_extra(s)? {
        damage *= 5.0;
        container.record_new_damage(damage);
    }
    let helmet = w.tag(s, HurtTag::DamagesHelmet)? && !w.helmet_empty(s)?;
    Ok(Some(PendingHurt {
        container,
        damage,
        original,
        item,
        blocked_amount,
        helmet,
    }))
}
/// `hurtServer` from just after `hurtHelmet`, on the live state.
pub fn hurt_after_helmet<W: HurtWorld>(
    s: &mut HurtState<W::Source>,
    w: &mut W,
    hit: PendingHurt<W::UseItem>,
) -> Result<bool, W::Error> {
    let Some(mut selected) = select_equipment_hurt(s, w, hit)? else {
        return Ok(false);
    };
    w.actually_hurt(s, &mut selected.hit.container, selected.damage)?;
    finish_equipment_hurt(s, w, selected)
}
/// A cooldown decision retained while the owner wears ordinary equipment.
#[derive(Debug)]
pub struct SelectedHurt<U> {
    pub hit: PendingHurt<U>,
    pub damage: f32,
    fresh: bool,
    cooldown: i32,
}
pub fn select_equipment_hurt<W: HurtWorld>(
    s: &mut HurtState<W::Source>,
    w: &mut W,
    mut hit: PendingHurt<W::UseItem>,
) -> Result<Option<SelectedHurt<W::UseItem>>, W::Error> {
    if hit.helmet {
        hit.damage *= 0.75;
        hit.container.record_new_damage(hit.damage);
    }
    if !hit.damage.is_finite() {
        hit.damage = f32::MAX;
        hit.container.record_new_damage(hit.damage);
    }
    let fresh = !(s.cooldown as f32 > 10.0 && !w.tag(s, HurtTag::BypassesCooldown)?);
    let (damage, cooldown) = if fresh {
        let cooldown = hit.container.post_attack_invulnerability_ticks();
        s.last_hurt = hit.damage;
        s.cooldown = cooldown;
        (hit.damage, cooldown)
    } else {
        if hit.damage <= s.last_hurt {
            return Ok(None);
        }
        hit.container.record_should_cause_side_effects(false);
        let cooldown = s.cooldown;
        hit.container
            .record_post_attack_invulnerability_ticks(cooldown);
        let dealt = hit.container.reduce(
            Reduction::Invulnerability,
            hit.damage,
            s.last_hurt,
            hit.damage - s.last_hurt,
        );
        (dealt, cooldown)
    };
    Ok(Some(SelectedHurt {
        hit,
        damage,
        fresh,
        cooldown,
    }))
}
pub fn finish_equipment_hurt<W: HurtWorld>(
    s: &mut HurtState<W::Source>,
    w: &mut W,
    selected: SelectedHurt<W::UseItem>,
) -> Result<bool, W::Error> {
    let SelectedHurt {
        hit,
        fresh,
        cooldown,
        ..
    } = selected;
    let PendingHurt {
        container,
        damage,
        original,
        item,
        blocked_amount,
        ..
    } = hit;
    let blocked = blocked_amount > 0.0;
    if !fresh {
        s.last_hurt = damage;
    }
    let ticks = container.post_attack_invulnerability_ticks();
    if ticks != cooldown {
        s.cooldown = ticks;
    }
    if fresh {
        s.hurt_duration = 10;
        s.hurt_time = s.hurt_duration;
    }
    w.resolve_mob(s)?;
    w.resolve_player(s)?;
    let side_effects = container.should_cause_side_effects();
    if side_effects {
        let component = w.blocking_component(item);
        if let Some(component) = component.filter(|_| blocked) {
            w.on_blocked(s, component)?;
        } else {
            w.broadcast_damage(s)?;
        }
        if !w.tag(s, HurtTag::NoImpact)? && (!blocked || damage > 0.0) {
            w.mark_hurt(s)?;
        }
        let fully_blocked = blocked && damage <= 0.0;
        if !w.tag(s, HurtTag::NoKnockback)? && !fully_blocked {
            w.knockback(s, damage, blocked)?;
        }
    }
    if w.dead_or_dying(s)? {
        if !w.death_protection(s)? {
            if side_effects {
                let sound = w.death_sound(s)?;
                w.make_sound(s, sound)?;
                w.secondary_sound(s)?;
            }
            w.die(s)?;
        }
    } else if side_effects {
        w.hurt_sound(s)?;
        w.secondary_sound(s)?;
    }
    let accepted = !blocked || damage > 0.0;
    if accepted {
        s.last_source = Some(w.source());
        s.last_stamp = w.game_time(s)?;
        w.effects_on_hurt(s, damage)?;
    }
    if w.is_server_player() {
        w.player_hurt_criterion(s, original, damage, blocked)?;
        if blocked_amount > 0.0 && blocked_amount < STAT_LIMIT {
            w.award_blocked(s, stat_amount(blocked_amount))?;
        }
    }
    w.attacker_criterion(s, original, damage, blocked)?;
    w.damage_post(s, container)?;
    Ok(accepted)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestHurtWorld {
        health: f32,
        blocked: f32,
        has_blocking_component: bool,
        incoming_side_effects: Option<bool>,
        pre_side_effects: Option<bool>,
        pre_seen: Vec<bool>,
        post_seen: Vec<bool>,
        events: Vec<&'static str>,
    }

    impl TestHurtWorld {
        fn new(health: f32) -> Self {
            Self {
                health,
                blocked: 0.0,
                has_blocking_component: false,
                incoming_side_effects: None,
                pre_side_effects: None,
                pre_seen: Vec::new(),
                post_seen: Vec::new(),
                events: Vec::new(),
            }
        }
    }

    impl HurtWorld for TestHurtWorld {
        type Error = ();
        type Source = u8;
        type UseItem = ();
        type Blocking = ();
        type Sound = ();

        fn source(&self) -> u8 {
            1
        }
        fn is_server_player(&self) -> bool {
            false
        }
        fn invulnerable(&mut self, _: &mut HurtState<u8>) -> Result<bool, ()> {
            Ok(false)
        }
        fn dead_or_dying(&mut self, _: &mut HurtState<u8>) -> Result<bool, ()> {
            Ok(self.health <= 0.0)
        }
        fn tag(&mut self, _: &mut HurtState<u8>, _: HurtTag) -> Result<bool, ()> {
            Ok(false)
        }
        fn fire_resistance(&mut self, _: &mut HurtState<u8>) -> Result<bool, ()> {
            Ok(false)
        }
        fn hurt_start(
            &mut self,
            _: &mut HurtState<u8>,
            container: &mut DamageContainer,
        ) -> Result<bool, ()> {
            assert!(container.should_cause_side_effects());
            if let Some(side_effects) = self.incoming_side_effects {
                container.record_should_cause_side_effects(side_effects);
            }
            Ok(false)
        }
        fn sleeping(&mut self, _: &mut HurtState<u8>) -> Result<bool, ()> {
            Ok(false)
        }
        fn stop_sleeping(&mut self, _: &mut HurtState<u8>) -> Result<(), ()> {
            Ok(())
        }
        fn use_item(&mut self, _: &mut HurtState<u8>) -> Result<(), ()> {
            Ok(())
        }
        fn apply_blocking(&mut self, _: &mut HurtState<u8>, _: f32) -> Result<f32, ()> {
            Ok(self.blocked)
        }
        fn freeze_hurts_extra(&mut self, _: &mut HurtState<u8>) -> Result<bool, ()> {
            Ok(false)
        }
        fn helmet_empty(&mut self, _: &mut HurtState<u8>) -> Result<bool, ()> {
            Ok(true)
        }
        fn hurt_helmet(&mut self, _: &mut HurtState<u8>, _: f32) -> Result<(), ()> {
            Ok(())
        }
        fn actually_hurt(
            &mut self,
            _: &mut HurtState<u8>,
            container: &mut DamageContainer,
            damage: f32,
        ) -> Result<(), ()> {
            self.pre_seen.push(container.should_cause_side_effects());
            if let Some(side_effects) = self.pre_side_effects {
                container.record_should_cause_side_effects(side_effects);
            }
            self.health -= damage;
            container.record_health_damage(damage);
            Ok(())
        }
        fn resolve_mob(&mut self, _: &mut HurtState<u8>) -> Result<(), ()> {
            Ok(())
        }
        fn resolve_player(&mut self, _: &mut HurtState<u8>) -> Result<(), ()> {
            Ok(())
        }
        fn blocking_component(&mut self, _: ()) -> Option<()> {
            self.has_blocking_component.then_some(())
        }
        fn on_blocked(&mut self, _: &mut HurtState<u8>, _: ()) -> Result<(), ()> {
            self.events.push("on_blocked");
            Ok(())
        }
        fn broadcast_damage(&mut self, _: &mut HurtState<u8>) -> Result<(), ()> {
            self.events.push("broadcast_damage");
            Ok(())
        }
        fn mark_hurt(&mut self, _: &mut HurtState<u8>) -> Result<(), ()> {
            self.events.push("mark_hurt");
            Ok(())
        }
        fn knockback(&mut self, _: &mut HurtState<u8>, _: f32, _: bool) -> Result<(), ()> {
            self.events.push("knockback");
            Ok(())
        }
        fn death_protection(&mut self, _: &mut HurtState<u8>) -> Result<bool, ()> {
            Ok(false)
        }
        fn death_sound(&mut self, _: &mut HurtState<u8>) -> Result<(), ()> {
            Ok(())
        }
        fn make_sound(&mut self, _: &mut HurtState<u8>, _: ()) -> Result<(), ()> {
            self.events.push("death_sound");
            Ok(())
        }
        fn secondary_sound(&mut self, _: &mut HurtState<u8>) -> Result<(), ()> {
            self.events.push("secondary_sound");
            Ok(())
        }
        fn die(&mut self, _: &mut HurtState<u8>) -> Result<(), ()> {
            self.events.push("die");
            Ok(())
        }
        fn hurt_sound(&mut self, _: &mut HurtState<u8>) -> Result<(), ()> {
            self.events.push("hurt_sound");
            Ok(())
        }
        fn game_time(&mut self, _: &mut HurtState<u8>) -> Result<i64, ()> {
            Ok(100)
        }
        fn effects_on_hurt(&mut self, _: &mut HurtState<u8>, _: f32) -> Result<(), ()> {
            Ok(())
        }
        fn player_hurt_criterion(
            &mut self,
            _: &mut HurtState<u8>,
            _: f32,
            _: f32,
            _: bool,
        ) -> Result<(), ()> {
            Ok(())
        }
        fn award_blocked(&mut self, _: &mut HurtState<u8>, _: i32) -> Result<(), ()> {
            Ok(())
        }
        fn attacker_criterion(
            &mut self,
            _: &mut HurtState<u8>,
            _: f32,
            _: f32,
            _: bool,
        ) -> Result<(), ()> {
            Ok(())
        }
        fn damage_post(
            &mut self,
            _: &mut HurtState<u8>,
            container: DamageContainer,
        ) -> Result<(), ()> {
            self.post_seen.push(container.should_cause_side_effects());
            Ok(())
        }
    }

    fn fresh_state() -> HurtState<u8> {
        HurtState {
            no_action_time: 0,
            cooldown: 0,
            last_hurt: 0.0,
            hurt_duration: 0,
            hurt_time: 0,
            last_source: None,
            last_stamp: 0,
        }
    }

    #[test]
    fn side_effects_switch_controls_broadcast_blocking_knockback_and_sounds() {
        // Clearing in incoming on a fresh hit suppresses all side effects while landing the hit.
        let mut s = fresh_state();
        let mut w = TestHurtWorld::new(20.0);
        w.incoming_side_effects = Some(false);
        assert!(hurt_server(&mut s, &mut w, 4.0).unwrap());
        assert_eq!(w.health, 16.0);
        assert_eq!((s.cooldown, s.last_hurt, s.hurt_time), (20, 4.0, 10));
        assert_eq!(w.pre_seen, [false]);
        assert_eq!(w.post_seen, [false]);
        assert!(w.events.is_empty());

        // Clearing in incoming on a lethal hit still calls die(), without death or secondary sound.
        let mut s = fresh_state();
        let mut w = TestHurtWorld::new(3.0);
        w.incoming_side_effects = Some(false);
        assert!(hurt_server(&mut s, &mut w, 5.0).unwrap());
        assert_eq!(w.events, ["die"]);
        assert_eq!(w.post_seen, [false]);

        // Clearing on a blocked hit with `BlocksAttacks` suppresses on_blocked, knockback and sounds.
        let mut s = fresh_state();
        let mut w = TestHurtWorld::new(20.0);
        w.blocked = 2.0;
        w.has_blocking_component = true;
        w.incoming_side_effects = Some(false);
        assert!(hurt_server(&mut s, &mut w, 5.0).unwrap());
        assert_eq!(w.health, 17.0);
        assert!(w.events.is_empty());

        // Synthetic partial block without `BlocksAttacks` keeps default damage broadcast.
        let mut s = fresh_state();
        let mut w = TestHurtWorld::new(20.0);
        w.blocked = 2.0;
        assert!(hurt_server(&mut s, &mut w, 5.0).unwrap());
        assert_eq!(w.health, 17.0);
        assert_eq!(
            w.events,
            [
                "broadcast_damage",
                "mark_hurt",
                "knockback",
                "hurt_sound",
                "secondary_sound"
            ]
        );

        // Re-enabling in Pre on a stronger cooldown hit triggers all fresh-hit side effects.
        let mut s = fresh_state();
        s.cooldown = 15;
        s.last_hurt = 2.0;
        let mut w = TestHurtWorld::new(20.0);
        w.pre_side_effects = Some(true);
        assert!(hurt_server(&mut s, &mut w, 6.0).unwrap());
        assert_eq!(w.health, 16.0);
        assert_eq!(
            s.hurt_time, 0,
            "cooldown hit keeps server hurt_time untouched"
        );
        assert_eq!(w.pre_seen, [false]);
        assert_eq!(w.post_seen, [true]);
        assert_eq!(
            w.events,
            [
                "broadcast_damage",
                "mark_hurt",
                "knockback",
                "hurt_sound",
                "secondary_sound"
            ]
        );
    }
}
