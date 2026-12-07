#![cfg(feature = "client")]
use crate::game::server_side::native_entity_refs::tests::with_client_game;
use {
    sunrise_items::items::ItemStack, sunrise_sim::first_person_sim::Hand, sunrise_sim::mobs::Mob,
};

#[test]
#[ignore = "daily"]
fn remote_mob_takes_only_adult_piglin_currency_with_free_offhand() {
    mod_platform::testing::with_mods(Vec::new().into(), || {
        with_client_game(|g| {
            let (pipe, _server) = sunrise_protocol::connection::Pipe::pair();
            g.connect_local(pipe, "PiglinUseTest").unwrap();
            g.player = Some(sunrise_sim::motion::PlayerMotion::new(
                g.motion,
                sunrise_core::geometry::Vec3::new(4.5, 100.0, 4.5),
            ));
            let kind = g.res.mob_types().get("minecraft:piglin").unwrap().clone();
            g.entities.mobs.push(Mob::new(
                7,
                kind,
                sunrise_core::geometry::Vec3::new(0.0, 100.0, 0.0),
                0.0,
            ));
            g.entities.mobs[0]
                .extra
                .set_slot_stack(sunrise_items::equipment::OFFHAND, None);
            g.entities.mobs[0].extra.age = 0;
            g.common.inventory[g.common.selected] = Some(ItemStack::new("minecraft:gold_ingot", 1));
            assert!(g.remote_mob_takes(0, Hand::Main));
            g.entities.mobs[0].extra.age = -24000;
            assert!(!g.remote_mob_takes(0, Hand::Main));
            g.entities.mobs[0].extra.age = 0;
            g.common.inventory[g.common.selected] =
                Some(ItemStack::new("minecraft:golden_apple", 1));
            assert!(!g.remote_mob_takes(0, Hand::Main));
            g.remote_use_item(Hand::Main);
            assert!(g.using.is_some());
            g.common.inventory[g.common.selected] = Some(ItemStack::new("minecraft:gold_ingot", 1));
            g.entities.mobs[0].extra.set_slot_stack(
                sunrise_items::equipment::OFFHAND,
                Some(ItemStack::new("minecraft:gold_ingot", 1)),
            );
            assert!(!g.remote_mob_takes(0, Hand::Main));
        })
    });
}

#[test]
#[ignore = "daily"]
fn remote_wolf_and_cat_collar_prediction_passes_to_offhand() {
    use crate::game::server_side::native_entity_refs::tests::with_game_role_client;
    use sunrise_core::nbt::Tag;
    use sunrise_core::prepared_test_support::{SERVER_INPUTS, STREAMING_INPUTS};
    use sunrise_gameplay_common::game::execution_role::ExecutionRole;

    let root = crate::prepared_test_root::prepared_root(&[STREAMING_INPUTS, SERVER_INPUTS]);
    mod_platform::testing::with_mods(Vec::new().into(), || {
        with_game_role_client(root, ExecutionRole::Client, |g| {
            let (pipe, _server) = sunrise_protocol::connection::Pipe::pair();
            g.connect_local(pipe, "CollarPredTest").unwrap();
            let owner = sunrise_sim::lan::playerdata::uuid_ints(
                g.client.remote.as_ref().unwrap().profile(),
            );
            g.player = Some(sunrise_sim::motion::PlayerMotion::new(
                g.motion,
                sunrise_core::geometry::Vec3::new(0.0, 100.0, 2.0),
            ));

            let wolf_kind = g.res.mob_types().get("minecraft:wolf").unwrap().clone();
            let mut wolf = Mob::new(
                8,
                wolf_kind,
                sunrise_core::geometry::Vec3::new(0.0, 100.0, 0.0),
                0.0,
            );
            wolf.extra.tame = true;
            wolf.extra.owner = Some(owner);
            wolf.extra.color = 11; // blue
            g.entities.mobs.push(wolf);

            // Same-color main-hand dye passes so the client tries the green dye in off-hand.
            g.common.inventory[g.common.selected] = Some(ItemStack::new("minecraft:blue_dye", 1));
            g.common.offhand = Some(ItemStack::new("minecraft:green_dye", 1));
            assert!(!g.remote_mob_takes(0, Hand::Main));
            assert!(g.remote_mob_takes(0, Hand::Off));

            // Tagged dye with !minecraft:dye also passes on wolf.
            let mut stripped = ItemStack::new("minecraft:red_dye", 1);
            stripped
                .data_mut()
                .set_other("!minecraft:dye", Some(Tag::Compound(Default::default())));
            g.common.inventory[g.common.selected] = Some(stripped);
            assert!(!g.remote_mob_takes(0, Hand::Main));

            // Non-owner holding differing dye passes.
            g.entities.mobs[0].extra.owner = Some([0, 0, 0, 99]);
            g.common.inventory[g.common.selected] = Some(ItemStack::new("minecraft:green_dye", 1));
            assert!(!g.remote_mob_takes(0, Hand::Main));
        });
    });
}
