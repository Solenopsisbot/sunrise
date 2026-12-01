impl crate::game::ServerGame<'_> {
    /// `BlockTransformer.TransformParticle.send`: its level event with an explicit excluded-player source.
    pub(in crate::game) fn transform_particle(
        &mut self,
        source: Option<sunrise_world::level::LevelEventPlayer>,
        particle: &str,
        pos: [i32; 3],
    ) {
        match particle {
            "scrape" => self.level_event_from(source, 3005, pos, 0),
            "wax_on" => self.level_event_from(source, 3003, pos, 0),
            "wax_off" => self.level_event_from(source, 3004, pos, 0),
            _ => {}
        }
    }
}
