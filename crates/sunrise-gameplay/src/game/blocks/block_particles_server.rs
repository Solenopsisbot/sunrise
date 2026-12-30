impl crate::game::ServerGame<'_> {
    /// `BlockTransformer.TransformParticle.send`: its level event.
    pub(in crate::game) fn transform_particle(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        source: Option<sunrise_world::level::LevelEventPlayer>,
        particle: &str,
        pos: [i32; 3],
    ) {
        match particle {
            "scrape" => self.level_event_from(lp, source, 3005, pos, 0),
            "wax_on" => self.level_event_from(lp, source, 3003, pos, 0),
            "wax_off" => self.level_event_from(lp, source, 3004, pos, 0),
            _ => {}
        }
    }
}
