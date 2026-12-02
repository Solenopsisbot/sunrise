//! `is_valid_spawn` answered by a block Part: a block's spawn rule follows where it stands,
//! which a formed multiblock needs (#7743). The Part refuses the cells that are inside the
//! formed structure and leaves the block's own rule answering everywhere else.
use mod_api::{
    BlockPart, EntityTypeKey, Hooks, Host, IsValidSpawnEvent, Registrar, RegistrationContext,
};
use sunrise_gameplay::game::native_entity_refs::tests::with_game;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_sim::mobs::{Species, spawn_rules};

/// Refuses spawning on its block where the block above is gold: a formed cell.
struct Formed(EntityTypeKey);

#[mod_api::sunrise_part]
impl BlockPart for Formed {
    fn is_valid_spawn(&self, host: &dyn Host, event: &mut IsValidSpawnEvent) {
        assert_eq!(
            event.entity_type, self.0,
            "the check names the type it would spawn"
        );
        let above = event
            .level
            .block_state(host, [event.pos.x, event.pos.y + 1, event.pos.z]);
        if above.is_some() && above == host.block_state_id("minecraft:gold_block") {
            event.spawnable = false;
        }
    }
}

struct FormedMod;

#[mod_api::__subscriptions]
impl Hooks for FormedMod {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let zombie = r.entity_type_key("minecraft:zombie");
        let stone = r.block_key("minecraft:stone");
        r.block_part(stone, Formed(zombie));
    }
}

/// `BlockState.isValidSpawn` of `pos`, as natural spawning and the nether portal ask it.
fn spawnable_on(game: &sunrise_gameplay::game::ServerGame<'_>, pos: [i32; 3]) -> bool {
    let w = game.mob_world_base(&[]);
    spawn_rules::is_valid_spawn(
        "minecraft:zombie",
        Species::Zombie,
        &w,
        pos[0],
        pos[1],
        pos[2],
    )
}

#[test]
#[ignore = "daily"]
fn a_block_part_answers_the_spawn_rule_at_its_own_position() {
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new("formed", Box::new(FormedMod))].into();
    sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
    mod_platform::testing::with_mods(mods, || {
        with_game(|game| {
            // An authoritative server asks the Parts, as client prediction does.
            game.options.dedicated = Some(Vec::new());
            game.build_registries();
            game.world.chunks.insert(
                (0, 0),
                std::sync::Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)),
            );
            let dirt = game
                .pack
                .assets
                .registry
                .default_state("minecraft:dirt")
                .unwrap();
            let stone = game
                .pack
                .assets
                .registry
                .default_state("minecraft:stone")
                .unwrap();
            let air = game
                .pack
                .assets
                .registry
                .default_state("minecraft:air")
                .unwrap();
            let gold = game
                .pack
                .assets
                .registry
                .default_state("minecraft:gold_block")
                .unwrap();
            game.world.set(0, 62, 0, dirt).unwrap();
            game.world.set(0, 63, 0, stone).unwrap();
            game.world.set(0, 64, 0, air).unwrap();
            game.world.set(0, 65, 0, air).unwrap();

            assert!(
                spawnable_on(game, [0, 63, 0]),
                "stone's own rule admits a zombie over open air"
            );

            // The structure forms: the cell above the stone is part of it.
            game.world.set(0, 64, 0, gold).unwrap();
            assert!(
                !spawnable_on(game, [0, 63, 0]),
                "the Part refuses the cell it is part of"
            );

            // Dirt carries no Part: the formed cell above it changes nothing.
            game.world.set(0, 63, 0, gold).unwrap();
            assert!(
                spawnable_on(game, [0, 62, 0]),
                "a block with no Part keeps its own rule"
            );

            // The structure comes apart: the Part stops answering no.
            game.world.set(0, 63, 0, stone).unwrap();
            assert!(
                !spawnable_on(game, [0, 63, 0]),
                "the formed cell still refuses"
            );
            game.world.set(0, 64, 0, air).unwrap();
            assert!(
                spawnable_on(game, [0, 63, 0]),
                "the stone Part admits the cell again once the structure is unformed"
            );
        })
    });
}
