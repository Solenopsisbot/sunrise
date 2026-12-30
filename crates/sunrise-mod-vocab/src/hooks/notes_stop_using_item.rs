//! The prose of `LivingRef::stop_using_item` (#7155), kept out of `notes.rs`.
pub trait Notes {
    #[notes = r#"### Stopping an item use

`living.stop_using_item(host)` is `LivingEntity.stopUsingItem`: the use ends without its release.

- No use-item Stop hook, no item's own release, no `release_using` and no use cooldown runs. The use is cleared before
  `on_stop_using` hears it, so a listener that stops or releases again finds none.
- It syncs the living flags to the player's own client and to observers, and sends `minecraft:item_interact_finish` to
  the target player's level. It refuses when that level is unavailable, on partial hosts, when the target is dead, and
  for a suspended outer player in a nested turn.
- A mob's goals see the stop: a charging crossbow resets to uncharged and a wandering trader clears its held drink.
  Admiring gold and a witch's drink are no use to stop."#]
    fn stop_using_item();
}
