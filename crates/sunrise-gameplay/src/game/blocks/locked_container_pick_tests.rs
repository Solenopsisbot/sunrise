//! Ctrl + Pick Block of a locked container, and placing the picked item.
use crate::game::game_tests::tests::server_game;
use sunrise_command::args::GameMode;
use sunrise_core::{
    nbt::{Tag, parse_snbt},
    position::BlockPos,
};
use sunrise_gameplay_common::game::{
    Hit,
    block_items::{BlockItemsGameExt1 as _, components},
    chat_common::ChatCommonGameExt1 as _,
};

const Y: i32 = 200;
const LOCK: &str = "{items:\"minecraft:diamond\"}";

/// `BaseContainerBlockEntity`'s lock and a hopper's `cooldownTime` ride the item and come back.
#[test]
#[ignore = "daily"]
fn a_picked_container_keeps_its_lock_and_cooldown() {
    let mut resources = None;
    let mut fixture = server_game(&mut resources);
    let game = fixture.game_mut();
    game.with_turn(|game, lp| {
        game.build_registries();
        game.set_allow_commands(true);
        game.set_mode(lp, GameMode::Creative);
        let mut chunk = sunrise_level::chunk::Chunk::empty(0, 0);
        chunk.lit = true;
        lp.common
            .lv
            .world
            .chunks
            .insert((0, 0), std::sync::Arc::new(chunk));
        lp.common
            .lv
            .block_ticks
            .add_empty_chunk(BlockPos::new(0, 0, 0).chunk())
            .unwrap();
        let lock = parse_snbt(LOCK).unwrap().0;
        // A hopper before its first tick, after an idle one (`pushItemsTick`), and cooling down.
        let rows = [
            ("hopper", -1, 0, Some(-1)),
            ("hopper", -1, 1, Some(0)),
            ("hopper", 6, 1, Some(5)),
            ("chest", 0, 0, None),
            ("trapped_chest", 0, 0, None),
            ("barrel", 0, 0, None),
            ("shulker_box", 0, 0, None),
            ("dispenser", 0, 0, None),
            ("dropper", 0, 0, None),
            ("crafter", 0, 0, None),
            ("furnace", 0, 0, None),
            ("blast_furnace", 0, 0, None),
            ("smoker", 0, 0, None),
            ("brewing_stand", 0, 0, None),
            ("beacon", 0, 0, None),
        ];
        for (i, (block, start, ticks, cooldown)) in rows.into_iter().enumerate() {
            for (z, locked) in [(1, true), (9, false)] {
                let (x, name) = (i as i32, format!("{block} locked={locked}"));
                let mut fields = Vec::new();
                if locked {
                    fields.push(format!("lock:{LOCK}"));
                }
                if cooldown.is_some() {
                    fields.push(format!("TransferCooldown:{start}"));
                }
                let data = fields.join(",");
                let command = format!("setblock {x} {Y} {z} minecraft:{block}{{{data}}}");
                assert!(game.run_command(lp, &command), "{command}");
                for _ in 0..ticks {
                    game.level_data.game_time += 1;
                    game.tick_hopper(lp, (x, Y, z));
                }

                let picked = game.picked_stack(lp, [x, Y, z], true).expect("an item");
                let patch = components(&picked);
                let want = locked.then_some(&lock);
                assert_eq!(patch.get_str("minecraft:lock"), want, "{name}");
                let data = patch.get_str("minecraft:block_entity_data");
                assert_eq!(data.and_then(|d| d.get("lock")), None, "{name}");
                assert_eq!(
                    data.and_then(|d| d.get("TransferCooldown")),
                    cooldown.map(Tag::Int).as_ref(),
                    "{name}"
                );
                let plain = game.picked_stack(lp, [x, Y, z], false).expect("an item");
                assert!(components(&plain).is_empty(), "{name}");

                let ground = [x, Y, z + 3];
                assert!(game.run_command(lp, &format!("setblock {x} {Y} {} stone", z + 3)));
                let hit = Hit {
                    pos: ground,
                    face: [0, 1, 0],
                    point: [f64::from(x) + 0.5, f64::from(Y) + 1.0, f64::from(z) + 3.5],
                    inside: false,
                };
                *game.held_mut(&mut lp.common) = Some(picked);
                assert!(game.use_hand(lp, Some(&hit)).unwrap(), "{name}");
                let placed = (x, Y + 1, z + 3);
                assert_eq!(lp.common.lv.world.block_lock(placed), want, "{name}");
                let saved = game
                    .block_entity_nbt(lp, [placed.0, placed.1, placed.2])
                    .expect("a placed block entity");
                assert_eq!(saved.get("lock"), want, "{name}");
                assert_eq!(
                    saved.get("TransferCooldown"),
                    cooldown.map(Tag::Int).as_ref(),
                    "{name}"
                );
            }
        }
    });
}
