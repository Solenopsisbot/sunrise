use super::*;
use sunrise_core::nbt::Tag;
use sunrise_protocol::packets::play::Clientbound as C;

fn system_message_overlays(rx: &std::sync::mpsc::Receiver<crate::lan::Out>) -> Vec<bool> {
    queued_play_packets(rx)
        .filter_map(|packet| match packet {
            C::SystemChat(message) => Some(message.overlay),
            _ => None,
        })
        .collect()
}

fn message_content() -> Tag {
    crate::lan::data::component_nbt(&crate::text::Text::literal("system message").component())
}

#[test]
fn system_messages_follow_chat_visibility_but_overlays_reach_hidden_chat() {
    let (mut hub, rx, _slab) = hub_with_sync(SyncData::empty());
    let uuid = hub.guests[0].uuid;

    for (visibility, expected_ordinary) in [(0, vec![false]), (1, vec![false]), (2, vec![])] {
        hub.guests
            .update(0, |guest| guest.info.chat_visibility = visibility);

        hub.system_message(message_content());
        assert_eq!(system_message_overlays(&rx), expected_ordinary);

        hub.system_message_to(message_content(), |name| name == "Bob");
        assert_eq!(system_message_overlays(&rx), expected_ordinary);

        hub.system_message_to_player(uuid, message_content());
        assert_eq!(system_message_overlays(&rx), expected_ordinary);

        hub.overlay_message(message_content());
        assert_eq!(system_message_overlays(&rx), vec![true]);
    }
}
