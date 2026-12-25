//! `chunk_load` hands the chunk it tells of, and a host that can write the chunk's own saved
//! data: a new chunk is marked as it is generated, and the save taken with it keeps the mark.
use mod_api::{
    AttachmentCodec, AttachmentDescriptor, AttachmentError, AttachmentKey, AttachmentStore,
    ChunkLoadEvent, Compound, Holder, Hooks, LevelHost, LevelRandomHost, ModEntry, Mods, Registrar,
    ServerHost, Tag,
};
use std::sync::{Arc, Mutex};
use sunrise_level::chunk::Chunk;

fn i32_codec() -> AttachmentCodec<i32> {
    AttachmentCodec {
        encode: |n, _| Ok(Some([("n".into(), Tag::Int(*n))].into())),
        decode: |saved: &Compound, _| match saved.get(&"n".into()) {
            Some(Tag::Int(n)) => Ok(*n),
            _ => Err(AttachmentError::Decode),
        },
    }
}

/// Marks a freshly generated chunk with its version, as a world-mod mod does.
struct Marker {
    key: Arc<Mutex<Option<AttachmentKey<i32>>>>,
}

#[mod_api::__subscriptions]
impl Hooks for Marker {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        let key = r
            .register_attachment_type(
                AttachmentDescriptor::new("chunk_load_test:version", || 0_i32)
                    .serialize(i32_codec()),
            )
            .unwrap();
        *self.key.lock().unwrap() = Some(key);
    }

    fn chunk_load(&self, host: &mut dyn ServerHost, event: &mut ChunkLoadEvent) {
        if event.new {
            self.key
                .lock()
                .unwrap()
                .clone()
                .unwrap()
                .set(host, Holder::Chunk(event.chunk.pos()), 7)
                .unwrap();
        }
    }
}

/// A save copy's attachments, read through the level host a typed attachment read takes.
struct SavedChunk(mod_api::Attachments);

impl LevelHost for SavedChunk {
    fn block_entity_data(&self, _: mod_api::BlockEntityRef) -> Option<Compound> {
        None
    }
}

impl LevelRandomHost for SavedChunk {
    fn attachments(&mut self) -> &mut dyn AttachmentStore {
        &mut self.0
    }
}

#[test]
#[ignore = "daily"]
fn a_chunk_load_listener_marks_a_new_chunk_and_the_save_keeps_it() {
    let key = Arc::new(Mutex::new(None));
    let mods: Mods = vec![ModEntry::new(
        "chunk_load_test",
        Box::new(Marker {
            key: Arc::clone(&key),
        }),
    )]
    .into();
    mod_platform::testing::with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_game(|game| {
            game.with_turn(|game, lp| {
                lp.common
                    .lv
                    .world
                    .chunks
                    .insert((2, -3), Arc::new(Chunk::empty(2, -3)));
                lp.common.lv.world.loaded_chunks.push((2, -3, true));
                game.server_chunks_loaded(lp);
                let key = key.lock().unwrap().clone().unwrap();
                assert_eq!(
                    key.get_existing(
                        &mut crate::game::server_side::ServerAt { g: game, lp },
                        Holder::Chunk([2, -3]),
                        |value| value.copied()
                    )
                    .unwrap(),
                    Some(7),
                    "the listener's write lands on the chunk it was told of"
                );
                // The copy a save writes carries it: `with_entities` is the save batch path.
                let copies =
                    game.with_entities(lp, [lp.common.lv.world.chunks.get(&(2, -3)).unwrap()]);
                let extras = copies[0]
                    .saved
                    .as_deref()
                    .expect("a resident column has saved data");
                let mut saved = SavedChunk(extras.attachments.clone());
                assert_eq!(
                    key.get_existing_in(&mut saved, Holder::Chunk([2, -3]), |value| value.copied())
                        .unwrap(),
                    Some(7),
                    "the save copy has the mark, so it survives the chunk's unload"
                );
            });
        });
    });
}
