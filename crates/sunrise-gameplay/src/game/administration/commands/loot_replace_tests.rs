//! `LootCommand.blockReplace` and `entityReplace`: `<slot>` is a numeric `SlotRanges` id.
use crate::game::native_entity_refs::tests::prepare_entity_ticking_neighborhood;
use crate::game::native_guest_turn_tests::with_guests_at;
use sunrise_core::geometry::Vec3;
use sunrise_core::position::ChunkPos;
use sunrise_core::prepared_test_support::SERVER_INPUTS;
use sunrise_gameplay_common::game::chat_common::ChatCommonGameExt1 as _;
use sunrise_gameplay_common::game::commands_common::Slot;
use sunrise_sim::motion::PlayerMotion;

type Game<'a> = crate::game::ServerGame<'a>;
type Turn = crate::game::server_side::ServerTurn;

fn table(items: &[&str]) -> String {
    let pools: Vec<String> = items
        .iter()
        .map(|item| format!("{{rolls:1,entries:[{{type:\"minecraft:item\",name:\"{item}\"}}]}}"))
        .collect();
    format!("{{pools:[{}]}}", pools.join(","))
}

fn with_player(test: impl FnOnce(&mut Game<'_>, &mut Turn)) {
    let root = crate::prepared_test_root::prepared_root(&[SERVER_INPUTS]);
    with_guests_at(root, |game| {
        game.with_turn(|game, lp| {
            prepare_entity_ticking_neighborhood(game, lp, ChunkPos::new(0, 0));
            game.set_allow_commands(true);
            game.load_server_loot();
            game.build_registries();
            let body = PlayerMotion::new(game.motion, Vec3::new(8.5, 64.0, 8.5));
            game.hold_console_body(lp, Box::new(body));
            assert!(game.run_command(lp, "scoreboard objectives add lg dummy"));
            test(game, lp);
        });
    });
}

/// The first message and the stored result of `command`.
fn run(game: &mut Game<'_>, lp: &mut Turn, command: &str) -> (Option<String>, i32) {
    assert!(game.run_command(lp, "scoreboard players set r lg 31"));
    game.server.chat_capture = Some(Vec::new());
    let _ = game.run_command(
        lp,
        &format!("execute store result score r lg run {command}"),
    );
    let said = game.server.chat_capture.take().unwrap_or_default();
    (
        said.first().map(sunrise_game_data::text::Text::plain),
        game.score
            .board
            .score("r", "lg")
            .map_or(i32::MIN, |s| s.value),
    )
}

fn item(game: &mut Game<'_>, lp: &mut Turn, slot: Slot) -> Option<String> {
    game.slot_get(lp, &slot).map(|s| s.item.to_string())
}

#[test]
#[ignore = "daily"]
fn loot_replace_block_takes_a_slot_by_its_number() {
    with_player(|game, lp| {
        assert!(game.run_command(lp, "setblock 4 64 4 chest"));
        let diamond = table(&["minecraft:diamond"]);
        let (said, result) = run(
            game,
            lp,
            &format!("loot replace block 4 64 4 hotbar.8 loot {diamond}"),
        );
        assert_eq!((said.as_deref(), result), (Some("Dropped 1 [Diamond]"), 1));
        assert_eq!(
            item(game, lp, Slot::Block([4, 64, 4], 8)).as_deref(),
            Some("minecraft:diamond")
        );
    });
}

#[test]
#[ignore = "daily"]
fn loot_replace_block_names_the_missing_slot_number() {
    with_player(|game, lp| {
        assert!(game.run_command(lp, "setblock 4 64 4 chest"));
        assert!(game.run_command(lp, "setblock 4 64 5 stone"));
        let diamond = table(&["minecraft:diamond"]);
        for (slot, number) in [("container.27", 27), ("weapon.mainhand", 98)] {
            let (said, _) = run(
                game,
                lp,
                &format!("loot replace block 4 64 4 {slot} loot {diamond}"),
            );
            assert_eq!(
                said,
                Some(format!("The target does not have slot {number}"))
            );
        }
        let (said, _) = run(
            game,
            lp,
            &format!("loot replace block 4 64 5 container.0 loot {diamond}"),
        );
        assert_eq!(
            said.as_deref(),
            Some("Target position 4, 64, 5 is not a container")
        );
    });
}

#[test]
#[ignore = "daily"]
fn loot_replace_entity_skips_a_slot_the_entity_lacks() {
    with_player(|game, lp| {
        assert!(game.run_command(lp, "summon armor_stand 4 64 4"));
        let diamond = table(&["minecraft:diamond"]);
        for target in ["@e[type=armor_stand] container.5", "@s mob.inventory.0"] {
            let (said, result) = run(
                game,
                lp,
                &format!("loot replace entity {target} loot {diamond}"),
            );
            assert_eq!(
                (said.as_deref(), result),
                (Some("Dropped 0 items"), 0),
                "{target}"
            );
        }
    });
}

#[test]
#[ignore = "daily"]
fn loot_replace_entity_counts_on_by_slot_number() {
    with_player(|game, lp| {
        let drops = [
            "minecraft:diamond",
            "minecraft:stick",
            "minecraft:iron_boots",
            "minecraft:iron_leggings",
            "minecraft:iron_chestplate",
            "minecraft:apple",
            "minecraft:string",
            "minecraft:wolf_armor",
        ];
        let (_, result) = run(
            game,
            lp,
            &format!(
                "loot replace entity @s weapon.mainhand 8 loot {}",
                table(&drops)
            ),
        );
        assert_eq!(result, 7, "no entity has slot 104");
        // 98..=103 then 105: hands, feet to head, body.
        let slots = [
            Slot::MainHand,
            Slot::Offhand,
            Slot::Armor(3),
            Slot::Armor(2),
            Slot::Armor(1),
            Slot::Armor(0),
        ];
        for (slot, drop) in slots.into_iter().zip(drops) {
            assert_eq!(
                item(game, lp, slot.clone()).as_deref(),
                Some(drop),
                "{slot:?}"
            );
        }
        let body = Slot::Equipment(sunrise_items::equipment::BODY);
        assert_eq!(
            item(game, lp, body).as_deref(),
            Some("minecraft:wolf_armor")
        );
    });
}
