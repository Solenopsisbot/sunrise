//! Pickup clicks on the armour slots of a backed blockless `player_equipment` menu (#7838).
use super::tests::{rec, with_equipment_menu_game};
use mod_api::{
    Hand, HostTransaction, ItemPlace, ItemResource, MenuRef, MenuSlotPlace, ModMenuOpen,
};
use sunrise_gameplay::game::ServerGame;
use sunrise_gameplay::game::server_side::native_menus::tests::mod_menu_guest;
use sunrise_gameplay::game::server_side::{ServerAt, ServerAtRef, ServerTurn};
use sunrise_gameplay_common::game::TryIntoApi;
use sunrise_gameplay_common::game::native_server::NativeServerGameExt1 as _;
use sunrise_items::items::ItemStack;

/// The head slot after two container and 36 player slots.
const HEAD: i32 = 38;

struct Backpack;
#[mod_api::__subscriptions]
impl mod_api::Hooks for Backpack {
    fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        let item = r.item_key("minecraft:shulker_box");
        r.item_container(&item, |_: &dyn mod_api::Host| Some(27));
    }
}

/// Runs `test` with guest 123 at a two-slot equipment menu backed by the box in their main hand.
fn with_backed_menu(test: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn, MenuRef, i32)) {
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
        "equipment_click_fixture",
        Box::new(Backpack),
    )]
    .into();
    mod_platform::testing::with_mods(mods.clone(), || {
        sunrise_gameplay_common::game::api_values::install_parts(&mods).unwrap();
        with_equipment_menu_game(2, |game| {
            game.with_turn(|game, lp| {
                let (_rx, key) = mod_menu_guest(game, lp);
                let record = &mut rec(game, 0).common;
                record.selected = 0;
                record.inventory[0] = Some(ItemStack::new("minecraft:shulker_box", 1));
                let player = game.player(lp, 123).unwrap();
                let menu = game
                    .player_open_mod_menu(
                        lp,
                        player,
                        ModMenuOpen::new(key, mod_api::Text::literal("Pack")),
                    )
                    .unwrap()
                    .unwrap();
                let window = menu.container_id(&ServerAtRef { g: game, lp }).unwrap();
                let places = (0..2)
                    .map(|slot| MenuSlotPlace::HeldItem {
                        hand: Hand::Main,
                        slot,
                    })
                    .collect();
                assert_eq!(
                    menu.back_slots(&mut ServerAt { g: game, lp }, places),
                    Ok(())
                );
                test(game, lp, menu, window);
            });
        });
    });
}

fn resource(item: &str) -> ItemResource {
    ItemResource::of(&ItemStack::new(item, 1).try_into_api().unwrap())
}

fn carry(game: &mut ServerGame<'_>, lp: &mut ServerTurn, menu: MenuRef, item: &str, count: u32) {
    let host: &mut dyn mod_api::ServerHost = &mut ServerAt { g: game, lp };
    let put = host.transaction(|host, tx| menu.cursor().insert(host, tx, &resource(item), count));
    assert_eq!(put, Ok(count));
}

fn drop_carried(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    menu: MenuRef,
    item: &str,
    count: u32,
) {
    let host: &mut dyn mod_api::ServerHost = &mut ServerAt { g: game, lp };
    let out = host.transaction(|host, tx| menu.cursor().extract(host, tx, &resource(item), count));
    assert_eq!(out, Ok(count));
}

fn carried(
    game: &mut ServerGame<'_>,
    lp: &mut ServerTurn,
    menu: MenuRef,
) -> (Option<ItemResource>, u32) {
    let host: &mut dyn mod_api::ServerHost = &mut ServerAt { g: game, lp };
    let cursor: ItemPlace = menu.cursor();
    (cursor.resource(host), cursor.amount(host))
}

fn worn(game: &mut ServerGame<'_>) -> Option<(String, u32)> {
    let helmet = rec(game, 0).common.armor[0].as_ref()?;
    Some((helmet.item.to_string(), helmet.count))
}

#[test]
#[ignore = "daily"]
fn a_pickup_click_refuses_dirt_on_the_head_slot() {
    with_backed_menu(|game, lp, menu, window| {
        carry(game, lp, menu, "minecraft:dirt", 3);
        for helmet in [None, Some(ItemStack::new("minecraft:iron_helmet", 1))] {
            rec(game, 0).common.armor[0] = helmet.clone();
            for button in [0, 1] {
                assert_eq!(
                    game.place_menu_click(lp, 123, window, HEAD, button, 0),
                    Some(true)
                );
                assert_eq!(rec(game, 0).common.armor[0], helmet);
                assert_eq!(
                    carried(game, lp, menu),
                    (Some(resource("minecraft:dirt")), 3)
                );
            }
        }
    });
}

#[test]
#[ignore = "daily"]
fn a_pickup_click_leaves_a_cursed_helmet_on() {
    with_backed_menu(|game, lp, menu, window| {
        let mut cursed = ItemStack::new("minecraft:iron_helmet", 1);
        cursed.set_crafting_enchantments(vec![("minecraft:binding_curse".into(), 1)]);
        rec(game, 0).common.armor[0] = Some(cursed.clone());
        assert_eq!(
            game.place_menu_click(lp, 123, window, HEAD, 0, 0),
            Some(true)
        );
        assert_eq!(rec(game, 0).common.armor[0].as_ref(), Some(&cursed));
        assert_eq!(carried(game, lp, menu), (None, 0));

        carry(game, lp, menu, "minecraft:diamond_helmet", 1);
        assert_eq!(
            game.place_menu_click(lp, 123, window, HEAD, 0, 0),
            Some(true)
        );
        assert_eq!(rec(game, 0).common.armor[0].as_ref(), Some(&cursed));
        assert_eq!(
            carried(game, lp, menu),
            (Some(resource("minecraft:diamond_helmet")), 1)
        );
    });
}

#[test]
#[ignore = "daily"]
fn a_pickup_click_equips_one_pumpkin_of_a_stack() {
    const PUMPKIN: &str = "minecraft:carved_pumpkin";
    with_backed_menu(|game, lp, menu, window| {
        rec(game, 0).common.armor[0] = None;
        carry(game, lp, menu, PUMPKIN, 5);
        // The second click finds the slot full.
        for _ in 0..2 {
            assert_eq!(
                game.place_menu_click(lp, 123, window, HEAD, 0, 0),
                Some(true)
            );
            assert_eq!(worn(game), Some((PUMPKIN.into(), 1)));
            assert_eq!(carried(game, lp, menu), (Some(resource(PUMPKIN)), 4));
        }

        // A stack over the slot's limit swaps with nothing; one pumpkin does.
        rec(game, 0).common.armor[0] = Some(ItemStack::new("minecraft:iron_helmet", 1));
        assert_eq!(
            game.place_menu_click(lp, 123, window, HEAD, 0, 0),
            Some(true)
        );
        assert_eq!(worn(game), Some(("minecraft:iron_helmet".into(), 1)));
        assert_eq!(carried(game, lp, menu), (Some(resource(PUMPKIN)), 4));
        drop_carried(game, lp, menu, PUMPKIN, 3);
        assert_eq!(
            game.place_menu_click(lp, 123, window, HEAD, 0, 0),
            Some(true)
        );
        assert_eq!(worn(game), Some((PUMPKIN.into(), 1)));
        assert_eq!(
            carried(game, lp, menu),
            (Some(resource("minecraft:iron_helmet")), 1)
        );
    });
}
