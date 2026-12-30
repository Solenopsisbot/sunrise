use crate::game::ServerGame;
use sunrise_game_data::text::{RED, Text};

/// `ServerPlayer.sendBuildLimitMessage` text: red `build.tooHigh` / `build.tooLow` with the limit.
pub(in crate::game) fn build_limit_text(too_high: bool, limit: i32) -> Text {
    Text::translate(
        if too_high {
            "build.tooHigh"
        } else {
            "build.tooLow"
        },
        &[Text::literal(limit.to_string())],
    )
    .with_color(RED)
}

impl ServerGame<'_> {
    /// `ServerPlayer.sendOverlayMessage`: queue an action-bar `SystemChat` packet.
    pub(in crate::game) fn server_send_overlay_message(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        message: Text,
    ) {
        assert!(
            self.is_logical_server(),
            "server_send_overlay_message called on Client role"
        );
        lp.pl
            .out
            .packets
            .push(sunrise_protocol::packets::play::Clientbound::SystemChat(
                sunrise_protocol::packets::play::SystemChat {
                    content: sunrise_sim::lan::data::component_nbt(&message.component()),
                    overlay: true,
                },
            ));
    }

    /// `ServerPlayer.sendBuildLimitMessage`: queue the red overlay with the limit.
    pub(in crate::game) fn server_send_build_limit_message(
        &mut self,
        lp: &mut crate::game::server_side::ServerTurn,
        too_high: bool,
        limit: i32,
    ) {
        self.server_send_overlay_message(lp, build_limit_text(too_high, limit));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_limit_text_uses_vanilla_translation_key_and_red_color() {
        assert_eq!(
            build_limit_text(true, 319),
            Text::translate("build.tooHigh", &[Text::literal("319")]).with_color(RED)
        );
        assert_eq!(
            build_limit_text(false, -64),
            Text::translate("build.tooLow", &[Text::literal("-64")]).with_color(RED)
        );
    }
}
