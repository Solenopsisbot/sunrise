#![cfg(test)]
#[cfg(test)]
#[path = "attachment_sync/codec_context_tests.rs"]
mod codec_context_tests;
#[cfg(test)]
#[path = "attachment_sync/general_snapshot_tests.rs"]
mod general_snapshot_tests;
#[cfg(test)]
#[path = "attachment_sync/route_cases_tests.rs"]
mod route_cases_tests;
#[cfg(test)]
#[path = "attachment_sync/transport_tests.rs"]
mod transport_tests;

use mod_api::{AttachmentDescriptor, AttachmentKey, ChunkSentEvent, ServerHost};
use std::sync::Mutex;
use sunrise_core::nbt::Tag;
use sunrise_mod_runtime::attachments::Holder;
use sunrise_protocol::{attachment_sync, buf::Reader, packets::play::Clientbound};
use sunrise_sim::{
    lan::PlayerSender,
    raw_payloads::{Side, Transport, connection::record_overhead},
};

struct WriteOnChunkSent(Mutex<Option<AttachmentKey<i32>>>);

#[mod_api::__subscriptions]
impl mod_api::Hooks for WriteOnChunkSent {
    fn register(&self, registrar: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        let key = registrar
            .register_attachment_type(
                AttachmentDescriptor::new("chunk_sent_sync:value", || 0i32)
                    .sync(transport_tests::VALUE_SYNC_CODEC),
            )
            .unwrap();
        *self.0.lock().unwrap() = Some(key);
    }

    fn chunk_sent(&self, host: &mut dyn ServerHost, event: &mut ChunkSentEvent) {
        if event.chunk.pos() == [0, 0] {
            let key = self.0.lock().unwrap().clone().unwrap();
            key.set(host, Holder::Chunk([0, 0]), 7).unwrap();
        }
    }
}

/// A send-hook write is part of the new watcher's first snapshot. The old
/// watcher receives the update and both see the new value exactly once.
#[test]
#[ignore = "daily"]
fn chunk_send_hook_syncs_the_new_and_existing_watchers_once() {
    use sunrise_gameplay::game::native_guest_turn_tests::with_resident_guests;

    mod_platform::__private::initialize().unwrap();
    let _phase = mod_platform::__private::RegistrationGuard::open();
    let mods = vec![mod_api::ModEntry::new(
        "chunk_sent_sync",
        Box::new(WriteOnChunkSent(Mutex::new(None))),
    )];
    mod_platform::testing::with_mods(mods.into(), || {
        with_resident_guests(|game| {
            let receivers = game.with_turn(|game, lp| {
                game.native_lifecycle.world_open_ready().unwrap();
                let hub = &mut game.server.lan.as_mut().unwrap().hub;
                let mut receivers = Vec::new();
                for conn in [12, 13] {
                    let transport = Transport::capture(Side::Server, record_overhead(&[])).unwrap();
                    transport
                        .accept(transport.local.manifest.entries())
                        .unwrap();
                    transport.finish_configuration().unwrap();
                    let (sender, queued) = PlayerSender::payload_executor_test_sender(transport);
                    hub.update_guest(conn, |guest| {
                        guest.sender = sender;
                        guest.max_unacknowledged = 64;
                        if conn == 12 {
                            guest.sent_chunks.insert((0, 0));
                        }
                    });
                    receivers.push(queued);
                }
                game.tick_server(lp, true).unwrap();
                for queued in &receivers {
                    assert!(queued().iter().all(|body| {
                        !matches!(
                            decode_packet(body),
                            Some(Clientbound::LevelChunkWithLight(_))
                        )
                    }));
                }
                for _ in 0..5 {
                    game.tick_server(lp, false).unwrap();
                    if received_origin_chunk(&receivers[1]()) {
                        break;
                    }
                }
                assert!(received_origin_chunk(&receivers[1]()));
                receivers
            });

            for (queued, replacement) in receivers.iter().zip([false, true]) {
                let messages: Vec<_> = queued()
                    .iter()
                    .filter_map(|body| match decode_packet(body)? {
                        Clientbound::CustomPayload(p) if p.channel == attachment_sync::CHANNEL => {
                            Some(attachment_sync::decode(&p.data).unwrap())
                        }
                        _ => None,
                    })
                    .filter(|message| message.holder == Holder::Chunk([0, 0]))
                    .collect();
                let [message] = messages.as_slice() else {
                    panic!("expected one attachment sync, got {messages:?}");
                };
                assert_eq!(message.replace, replacement);
                let [change] = message.changes.as_slice() else {
                    panic!("expected one attachment value, got {:?}", message.changes);
                };
                assert_eq!(
                    change.value.as_ref().unwrap().get_str("n"),
                    Some(&Tag::Int(7))
                );
            }
        });
    });
}

fn received_origin_chunk(packets: &[Vec<u8>]) -> bool {
    packets.iter().any(|body| {
        matches!(decode_packet(body), Some(Clientbound::LevelChunkWithLight(c))
            if (c.x, c.z) == (0, 0))
    })
}

fn decode_packet(body: &[u8]) -> Option<Clientbound> {
    let mut reader = Reader::new(body);
    Clientbound::decode(reader.varint().ok()?, reader.rest()).ok()
}
