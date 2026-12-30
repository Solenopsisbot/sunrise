//! A mod block that pays experience by what its block entity holds: a player's break removes the
//! block first, so `exp_drop` is lent the saved contents as `block_drops` is.
use mod_api::{Block, BlockPart, BlocksEvent, ExpDropEvent, Hooks, LevelHost, ModEntry, Registrar};
use std::sync::{Arc, Mutex};
use sunrise_core::{
    geometry::Vec3,
    nbt::{Compound, Tag},
    position::ChunkPos,
};
use sunrise_gameplay::game::native_entity_refs::tests::{
    fixture_root, run_fresh_cases, with_game_at,
};
use sunrise_level::{
    chunk::Chunk,
    containers::{BlockEntity, ModBlockEntity, ModBlockEntityFields},
};
use sunrise_sim::motion::PlayerMotion;

const NAME: &str = "cut_layout::game::server_side::native_hooks_server::exp_drop_contents_tests::a_player_break_pays_by_the_block_entitys_contents";

/// Whether each ask came with a resident handle, and the amount it paid.
type Asked = Arc<Mutex<Vec<(bool, Option<i32>)>>>;

struct PayContents(Asked);
#[mod_api::sunrise_part]
impl BlockPart for PayContents {
    fn exp_drop(&self, level: &dyn LevelHost, event: &mut ExpDropEvent<'_>) -> Option<i32> {
        let resident = event
            .block_entity
            .and_then(|entity| level.block_entity_data(entity));
        let paid = match resident
            .as_ref()
            .or(event.block_entity_data)?
            .get_str("stored")
        {
            Some(Tag::Int(stored)) => Some(*stored),
            _ => None,
        };
        let handle = event.block_entity.is_some();
        self.0.lock().unwrap().push((handle, paid));
        paid
    }
}

struct Store(Asked);
#[mod_api::__subscriptions]
impl Hooks for Store {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        r.block_entity_type("store")
            .blocks(&["xp_store:jar"])
            .build();
        let jar = r.block_key("xp_store:jar");
        r.block_part(jar, PayContents(self.0.clone()));
    }
    fn blocks(&self, _: &mod_api::RegistrationContext, event: &mut BlocksEvent<'_>) {
        event
            .register(Block::new("xp_store:jar", "minecraft:dirt").with_item(false))
            .unwrap();
    }
}

#[test]
#[ignore = "daily"]
fn a_player_break_pays_by_the_block_entitys_contents() {
    if run_fresh_cases(NAME, "SUNRISE_XP_STORE_CHILD", &["break"]) {
        return;
    }
    let asked = Asked::default();
    let mods: mod_api::Mods =
        vec![ModEntry::new("xp_store", Box::new(Store(asked.clone())))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        let root =
            sunrise_gameplay_common::game::mods::content_root(&fixture_root(), &Default::default())
                .unwrap();
        with_game_at(root.prepared().to_path_buf(), |game| {
            game.with_turn(|game, lp| {
                game.options.dedicated = Some(Vec::new());
                game.hold_console_body(
                    lp,
                    Box::new(PlayerMotion::new(game.motion, Vec3::new(1.5, 64.0, 2.5))),
                );
                lp.common.pl.creative = false;
                let world = &mut lp.common.lv.world;
                world.chunks.insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                lp.common
                    .lv
                    .block_ticks
                    .add_empty_chunk(ChunkPos::new(0, 0))
                    .unwrap();
                let jar = game
                    .pack
                    .assets
                    .registry
                    .default_state("xp_store:jar")
                    .unwrap();
                lp.common.lv.world.set(1, 64, 1, jar).unwrap();
                lp.common.lv.world.block_entities.insert(
                    (1, 64, 1),
                    BlockEntity::Mod(Box::new(ModBlockEntity::new(
                        "xp_store:store".into(),
                        ModBlockEntityFields {
                            nbt: Compound::from([("stored".into(), Tag::Int(23))]),
                            ..Default::default()
                        },
                    ))),
                );

                assert!(game.break_block_as_player(lp, [1, 64, 1], None).unwrap());

                assert_eq!(*asked.lock().unwrap(), [(false, Some(23))]);
                let orbs = lp.common.lv.bodies.orbs.iter();
                let paid: u32 = orbs
                    .map(|(_, orb)| orb.value.max(0) as u32 * orb.count)
                    .sum();
                assert_eq!(paid, 23);
            })
        });
    });
}
