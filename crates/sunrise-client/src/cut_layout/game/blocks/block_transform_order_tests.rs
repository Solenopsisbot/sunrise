//! `BlockTransformer.transformBlock` around its `setBlock`: what is published before the write,
//! what after it, and a rule that answers the state already there.
use std::sync::Arc;
use sunrise_gameplay::game::ServerGame;
use sunrise_gameplay::game::native_entity_refs::tests::{bind_local_player, with_game_at};
use sunrise_gameplay::game::server_side::ServerTurn;
use sunrise_gameplay_common::game::Hit;
use sunrise_gameplay_common::game::transactions::{After, TransactionsGameExt as _};
use sunrise_items::items::ItemStack;
use sunrise_level::chunk::Chunk;
use sunrise_world::chunk::BlockState;

const POS: [i32; 3] = [2, 64, 2];

fn with_tool(
    tool: &ItemStack,
    block: &str,
    test: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn),
) {
    with_game_at(crate::prepared_test_root::prepared_root(&[]), |game| {
        game.with_turn(|game, lp| {
            // A console handle resolves only on a serving server.
            game.server.serving =
                Some(sunrise_gameplay::game::server_side::integrated::Serving::fixture(0));
            game.server.players.forged_actor().name = Some("Tiller".into());
            game.hold_console_body(
                lp,
                Box::new(sunrise_sim::motion::PlayerMotion::new(
                    game.motion,
                    sunrise_core::geometry::Vec3::new(2.5, 64.0, 3.5),
                )),
            );
            bind_local_player(game, lp, 20, 123);
            *game.common.held_mut(&mut lp.common) = Some(tool.clone());
            let mut chunk = Chunk::empty(0, 0);
            chunk.lit = true; // a FULL read of a hand-made column finds it ready
            lp.common.lv.world.chunks.insert((0, 0), Arc::new(chunk));
            let state = game.pack.assets.registry.default_state(block).unwrap();
            let [x, y, z] = POS;
            lp.common.lv.world.set(x, y, z, state).unwrap();
            test(game, lp);
        });
    });
}

fn hit() -> Hit {
    Hit {
        pos: POS,
        face: [0, 1, 0],
        point: [2.5, 65.0, 2.5],
        inside: false,
    }
}

/// The transform's queue entries in publication order.
fn queued(game: &ServerGame<'_>) -> Vec<&'static str> {
    let frame = game
        .common
        .transactions
        .last()
        .expect("an open transaction");
    frame
        .after
        .iter()
        .filter_map(|tagged| match &tagged.after {
            After::BlockTransformUse(used) => Some(if used.drops.is_empty() {
                "use"
            } else {
                "use with drops"
            }),
            After::Block(_) => Some("write"),
            After::BlockTransform(_) => Some("effects"),
            _ => None,
        })
        .collect()
}

#[test]
#[ignore = "daily"]
fn a_hoe_on_rooted_dirt_drops_and_wears_before_the_write_and_sounds_after_it() {
    let hoe = ItemStack::new("minecraft:iron_hoe", 1);
    with_tool(&hoe, "minecraft:rooted_dirt", |game, lp| {
        let order: Result<_, _> = game.storage_transaction(lp, |game, lp, _| {
            assert!(game.use_block_transformer(lp, &hoe, &hit()).unwrap());
            assert!(lp.common.lv.bodies.items.iter().next().is_none());
            Ok::<_, ()>(queued(game))
        });
        assert_eq!(order, Ok(vec!["use with drops", "write", "effects"]));

        let dirt = game
            .pack
            .assets
            .registry
            .default_state("minecraft:dirt")
            .unwrap();
        assert_eq!(lp.common.lv.world.block(POS[0], POS[1], POS[2]), dirt);
        let dropped: Vec<_> = (lp.common.lv.bodies.items.iter())
            .map(|(_, item)| (item.stack.item.to_string(), item.stack.count))
            .collect();
        assert_eq!(dropped, [("minecraft:hanging_roots".to_owned(), 1)]);
        assert_eq!(game.common.held(&lp.common).unwrap().damage, 1);
        assert_eq!(lp.common.pl.stats.get("used", "minecraft:iron_hoe"), 1);
    });
}

#[test]
#[ignore = "daily"]
fn a_transform_to_the_state_already_there_still_acts_and_wears_the_tool() {
    use sunrise_sim::block_transform::Transformers;
    let hoe = ItemStack::new("minecraft:iron_hoe", 1);
    with_tool(&hoe, "minecraft:dirt", |game, lp| {
        let rules = serde_json::json!([{
            "block_state_provider": {
                "type": "minecraft:rule_based",
                "rules": [{
                    "if_true": {
                        "type": "minecraft:matching_blocks",
                        "blocks": "minecraft:dirt"
                    },
                    "then": { "id": "minecraft:dirt" }
                }]
            },
            "sound": "minecraft:item.hoe.till",
            "item_damage_per_use": 2
        }]);
        let registry = game.pack.assets.registry;
        let transformers = Transformers::build([("minecraft:hoe", &rules)], registry).unwrap();
        // A server reads its world's table, not the resources'.
        let tables = game.server.world_tables.0.as_mut();
        tables.expect("the fixture loads world tables").transformers = Arc::new(transformers);
        let before = lp.common.lv.world.block(POS[0], POS[1], POS[2]);

        let order: Result<_, _> = game.storage_transaction(lp, |game, lp, _| {
            assert!(game.use_block_transformer(lp, &hoe, &hit()).unwrap());
            Ok::<_, ()>(queued(game))
        });
        assert_eq!(order, Ok(vec!["use", "effects"]), "nothing is written");
        assert_eq!(lp.common.lv.world.block(POS[0], POS[1], POS[2]), before);
        assert_eq!(game.common.held(&lp.common).unwrap().damage, 2);
        assert_eq!(lp.common.pl.stats.get("used", "minecraft:iron_hoe"), 1);
    });
}

/// Uses `axe` on `state` and tells whether `advancement` is done after it.
fn axe_grants(state: BlockState, advancement: &str) -> bool {
    let axe = ItemStack::new("minecraft:iron_axe", 1);
    let mut done = false;
    with_tool(&axe, &state.name, |game, lp| {
        let old = game.pack.assets.registry.resolve(&state).unwrap();
        lp.common.lv.world.set(POS[0], POS[1], POS[2], old).unwrap();
        let is_done = |game: &ServerGame<'_>, lp: &ServerTurn| {
            let tree = &game.common.adv.tree;
            let wanted = tree.list.iter().find(|a| a.id == advancement);
            (lp.common.pl.adv_progress).done(wanted.expect("the use loads the advancements"))
        };
        let granted: Result<_, ()> = game.storage_transaction(lp, |game, lp, _| {
            assert!(game.use_block_transformer(lp, &axe, &hit()).unwrap());
            Ok(is_done(game, lp))
        });
        assert_eq!(granted, Ok(false), "the grant waits for the commit");
        assert_ne!(lp.common.lv.world.block(POS[0], POS[1], POS[2]), old);
        done = is_done(game, lp);
    });
    done
}

fn block(name: &str, properties: &[(&str, &str)]) -> BlockState {
    BlockState {
        name: name.into(),
        properties: (properties.iter())
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect(),
    }
}

/// Both advancements check the clicked block with `location_check`, before `setBlock`.
#[test]
#[ignore = "daily"]
fn an_axe_grants_wax_off_and_lighten_up_by_the_block_it_scraped() {
    let waxed = block("minecraft:waxed_copper_block", &[]);
    assert!(axe_grants(waxed, "minecraft:husbandry/wax_off"));
    let bulb = |lit| {
        let properties = [("lit", lit), ("powered", "false")];
        block("minecraft:exposed_copper_bulb", &properties)
    };
    let lighten_up = "minecraft:adventure/lighten_up";
    assert!(axe_grants(bulb("true"), lighten_up));
    assert!(!axe_grants(bulb("false"), lighten_up));
}
