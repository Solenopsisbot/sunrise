//! Common jukebox helpers shared by server simulation and client playback/prediction.
use sunrise_core::{
    geometry::{Aabb, Vec3},
    position::BlockPos,
};
use sunrise_items::items::ItemStack;
use sunrise_level::containers::{BlockEntity, Jukebox};
use sunrise_sim::mobs::Species;
pub use sunrise_sim::save::{jukebox_playable, settle_loaded_song, song_of_record};

/// The jukebox's redstone signal (15 while a song plays) and comparator output.
pub fn jukebox_signals(
    world: &sunrise_level::world::World,
    items: &sunrise_items::items::Items,
    pos: BlockPos,
) -> Option<(i32, i32)> {
    match world.block_entities.get(&(pos.x, pos.y, pos.z)) {
        Some(BlockEntity::Jukebox(j)) => {
            let comparator = j
                .record()
                .and_then(|r| song_of_record(r, items))
                .and_then(|s| items.songs.get(&s).map(|song| song.comparator))
                .unwrap_or(0);
            Some((if j.playing { 15 } else { 0 }, comparator))
        }
        _ => None,
    }
}

impl crate::game::CommonGame<'_> {
    pub fn jukebox<'a>(
        &self,
        lp: &'a crate::game::CommonTurn,
        pos: [i32; 3],
    ) -> Option<&'a Jukebox> {
        match lp.lv.world.block_entities.get(&(pos[0], pos[1], pos[2])) {
            Some(BlockEntity::Jukebox(j)) => Some(j),
            _ => None,
        }
    }

    /// `JukeboxBlock.HAS_RECORD`, the state both clicks are decided by.
    pub(in crate::game) fn jukebox_has_record(
        &self,
        lp: &crate::game::CommonTurn,
        pos: [i32; 3],
    ) -> bool {
        let state = lp.lv.world.block(pos[0], pos[1], pos[2]);
        self.pack
            .assets
            .registry
            .state(state)
            .and_then(|s| s.properties.get("has_record"))
            .is_some_and(|v| v == "true")
    }

    /// `JukeboxBlock.useItemOn`: whether the jukebox at `pos` takes the click.
    pub fn jukebox_takes(
        &self,
        lp: &crate::game::CommonTurn,
        pos: [i32; 3],
        held: Option<&ItemStack>,
    ) -> bool {
        let state = lp.lv.world.block(pos[0], pos[1], pos[2]);
        if &*self.res.facts().get(state).name != "minecraft:jukebox" {
            return false;
        }
        self.jukebox_has_record(lp, pos)
            || held.is_some_and(|stack| jukebox_playable(stack, self.res.items()).is_some())
    }

    /// `LevelEventHandler.notifyNearbyEntities`: parrots within three blocks dance or stop.
    pub fn notify_record_playing(
        &mut self,
        lp: &mut crate::game::CommonTurn,
        pos: [i32; 3],
        playing: bool,
    ) {
        let min = Vec3::new(f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2]));
        let area = Aabb::new(min, min.add_vector(Vec3::new(1.0, 1.0, 1.0)))
            .inflate(Vec3::new(3.0, 3.0, 3.0));
        let lv = &mut *lp.lv;
        for (key, m) in lv.bodies.mobs.iter_mut() {
            if m.species() == Species::Parrot
                && lv
                    .store
                    .base(key)
                    .is_some_and(|base| m.bounds(base).intersects(area))
            {
                m.extra.party_jukebox = playing.then_some(pos);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sunrise_core::nbt::Tag;
    use sunrise_items::items::{Items, Song};

    const LENGTH: i64 = 100;

    fn items() -> Items {
        let song = Song {
            sound: "demo:tune".into(),
            length_ticks: LENGTH,
            comparator: 7,
            description: Default::default(),
        };
        let mut items = Items::default();
        items.songs = std::sync::Arc::new([("minecraft:tune".to_owned(), song)].into());
        items
    }

    fn disc(song: &str) -> ItemStack {
        let mut stack = ItemStack::new("minecraft:stick", 1);
        stack
            .data_mut()
            .set_other("minecraft:jukebox_playable", Some(Tag::String(song.into())));
        stack
    }

    fn jukebox(record: Option<ItemStack>, clock: Option<i64>) -> BlockEntity {
        BlockEntity::Jukebox(Jukebox {
            items: [record],
            ticks: clock.unwrap_or(0),
            song_clock_present: clock.is_some(),
            playing: clock.is_some(),
        })
    }

    fn settled(mut entity: BlockEntity, previous: Option<&BlockEntity>) -> Option<i64> {
        settle_loaded_song(&mut entity, previous, &items());
        let BlockEntity::Jukebox(j) = entity else {
            unreachable!()
        };
        assert_eq!(j.playing, j.song_clock_present);
        assert!(j.playing || j.ticks == 0);
        j.song_clock_present.then_some(j.ticks)
    }

    #[test]
    fn a_loaded_clock_plays_until_a_second_past_the_song() {
        for (clock, want) in [
            (None, None),
            (Some(i64::MIN), Some(i64::MIN)),
            (Some(-1), Some(-1)),
            (Some(0), Some(0)),
            (Some(LENGTH + 19), Some(LENGTH + 19)),
            (Some(LENGTH + 20), None),
            (Some(LENGTH + 21), None),
            (Some(i64::MAX), None),
        ] {
            let got = settled(jukebox(Some(disc("minecraft:tune")), clock), None);
            assert_eq!(got, want, "{clock:?}");
        }
    }

    #[test]
    fn a_loaded_clock_needs_a_record_with_a_song() {
        let stick = ItemStack::new("minecraft:stick", 1);
        assert_eq!(settled(jukebox(None, Some(5)), None), None);
        assert_eq!(settled(jukebox(Some(stick), Some(5)), None), None);
        let unknown = jukebox(Some(disc("demo:unknown")), Some(5));
        assert_eq!(settled(unknown, None), None);
        assert_eq!(settled(jukebox(Some(disc("tune")), Some(5)), None), Some(5));
    }

    #[test]
    fn a_load_that_sets_no_song_keeps_the_same_records_song() {
        let playing = jukebox(Some(disc("minecraft:tune")), Some(41));
        let load = |song: &str, clock| settled(jukebox(Some(disc(song)), clock), Some(&playing));
        assert_eq!(load("minecraft:tune", Some(LENGTH + 20)), Some(41));
        assert_eq!(load("minecraft:tune", None), Some(41));
        assert_eq!(load("minecraft:tune", Some(7)), Some(7));
        assert_eq!(load("demo:unknown", Some(7)), None);
        assert_eq!(settled(jukebox(None, None), Some(&playing)), None);
    }
}
