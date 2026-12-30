//! `EntityType.canSpawn` on entities read back from a saved chunk in Peaceful.

use std::collections::HashSet;
use std::sync::Arc;
use sunrise_core::nbt::Tag;
use sunrise_gameplay::game::{
    ServerGame, native_entity_refs::tests::with_game, server_side::ServerTurn,
};
use sunrise_gameplay_common::game::commands_common::CommandsCommonGameExt2 as _;
use sunrise_level::{
    chunk::Chunk,
    world::{EntityReadGen, LoadedEntityChunk, PendingEntity},
};
use sunrise_sim::entity_nbt;

const PEACEFUL: u8 = 0;
const EASY: u8 = 1;
const CHUNK: (i32, i32) = (5, 0);

/// An Easy world with [`CHUNK`] loaded. Nothing ticks, as outside the simulation distance.
fn with_chunk(test: impl FnOnce(&mut ServerGame<'_>, &mut ServerTurn)) {
    mod_platform::testing::with_mods(Default::default(), || {
        with_game(|game| {
            game.with_turn(|game, lp| {
                lp.common.lv.world.chunks.clear();
                insert_chunk(lp);
                game.set_difficulty_forced(lp, EASY);
                test(game, lp);
            });
        });
    });
}

fn insert_chunk(lp: &mut ServerTurn) {
    let chunk = Arc::new(Chunk::empty(CHUNK.0, CHUNK.1));
    lp.common.lv.world.chunks.insert(CHUNK, chunk);
}

fn uuid(n: i32) -> [i32; 4] {
    [26, 3, 0, n]
}

fn summon(game: &mut ServerGame<'_>, lp: &mut ServerTurn, kind: &str, nbt: &str) {
    let at = [84.5, 64.0, 4.5];
    let target = game.summon_with_nbt(lp, kind, at, nbt).unwrap();
    assert!(target.is_some(), "{kind}");
}

/// Save the chunk, unload it, and return the root records left on disk.
fn unload(game: &mut ServerGame<'_>, lp: &mut ServerTurn) -> Vec<Tag> {
    let keys = HashSet::from([CHUNK]);
    let (records, refused) = game.unloading_entity_snapshots(lp, &keys);
    assert!(refused.is_empty());
    lp.lv.save.0.save_entities_later(records).unwrap();
    game.remove_unloading_entities(lp, &keys);
    lp.common.lv.world.chunks.remove(&CHUNK);
    lp.lv.save.0.flush().unwrap();
    assert_eq!(lp.common.lv.store.iter_live_bases().count(), 0);
    lp.lv.save.0.load_entities(CHUNK.0, CHUNK.1).unwrap()
}

/// Load the chunk again through the chunk loader's entity admission.
fn reload(game: &mut ServerGame<'_>, lp: &mut ServerTurn) {
    let records = lp.lv.save.0.load_entities(CHUNK.0, CHUNK.1).unwrap();
    insert_chunk(lp);
    lp.common.lv.world.loaded_entities.push(LoadedEntityChunk {
        key: CHUNK,
        read_gen: EntityReadGen::NonDisk,
        entities: records
            .into_iter()
            .map(PendingEntity::from_disk_section)
            .collect(),
    });
    game.spawn_loaded_entities(lp);
}

fn loaded(game: &ServerGame<'_>, lp: &ServerTurn, numbers: &[i32]) -> Vec<i32> {
    let held = |n: &i32| game.target_with_uuid(lp, uuid(*n)).is_some();
    numbers.iter().copied().filter(held).collect()
}

/// The UUID numbers riding entity `n` directly.
fn riders(game: &ServerGame<'_>, lp: &ServerTurn, n: i32) -> Vec<i32> {
    let bases = || lp.common.lv.store.iter_live_bases().map(|(_, base)| base);
    let vehicle = bases().find(|base| base.uuid == uuid(n)).unwrap();
    game.mob_passenger_ids(lp, vehicle.id.get())
        .into_iter()
        .map(|id| bases().find(|base| base.id.get() == id).unwrap().uuid[3])
        .collect()
}

#[test]
#[ignore = "daily"]
fn a_chunk_loaded_in_peaceful_leaves_out_its_saved_hostile_mobs_for_good() {
    const HOSTILE: [(&str, i32); 3] = [
        ("minecraft:zombie", 1),
        ("minecraft:slime", 2),
        ("minecraft:zombified_piglin", 3),
    ];
    // Shulkers and piglins are monsters whose type is still allowed in Peaceful.
    const ALLOWED: [(&str, i32); 6] = [
        ("minecraft:pig", 4),
        ("minecraft:villager", 5),
        ("minecraft:armor_stand", 6),
        ("minecraft:shulker", 7),
        ("minecraft:piglin", 8),
        ("minecraft:iron_golem", 9),
    ];
    with_chunk(|game, lp| {
        for (kind, n) in HOSTILE.into_iter().chain(ALLOWED) {
            let nbt = format!("{{UUID:[I;26,3,0,{n}],PersistenceRequired:1b,NoAI:1b}}");
            summon(game, lp, kind, &nbt);
        }
        let all = [1, 2, 3, 4, 5, 6, 7, 8, 9];
        let allowed = [4, 5, 6, 7, 8, 9];

        // Easy loads every record.
        assert_eq!(unload(game, lp).len(), all.len());
        reload(game, lp);
        assert_eq!(loaded(game, lp, &all), all);

        assert_eq!(unload(game, lp).len(), all.len());
        game.set_difficulty_forced(lp, PEACEFUL);
        reload(game, lp);
        assert_eq!(loaded(game, lp, &all), allowed);

        // Neither the loaded chunk nor its next save brings them back on Easy.
        game.set_difficulty_forced(lp, EASY);
        game.spawn_loaded_entities(lp);
        assert_eq!(loaded(game, lp, &all), allowed);
        let mut saved: Vec<_> = unload(game, lp)
            .iter()
            .map(|tag| entity_nbt::uuid(tag).unwrap()[3])
            .collect();
        saved.sort_unstable();
        assert_eq!(saved, allowed);
        reload(game, lp);
        assert_eq!(loaded(game, lp, &all), allowed);
    });
}

#[test]
#[ignore = "daily"]
fn a_chunk_of_only_hostile_mobs_loaded_in_peaceful_is_saved_empty() {
    with_chunk(|game, lp| {
        let nbt = "{UUID:[I;26,3,0,1],PersistenceRequired:1b}";
        summon(game, lp, "minecraft:zombie", nbt);
        assert_eq!(unload(game, lp).len(), 1);
        game.set_difficulty_forced(lp, PEACEFUL);
        reload(game, lp);
        assert!(loaded(game, lp, &[1]).is_empty());
        game.set_difficulty_forced(lp, EASY);
        assert!(unload(game, lp).is_empty());
        reload(game, lp);
        assert!(loaded(game, lp, &[1]).is_empty());
    });
}

/// `EntityType.loadEntityRecursive`: a refused vehicle takes its whole tree with it, and
/// `loadPassengersRecursive` only passes over a refused passenger, with its own riders.
#[test]
#[ignore = "daily"]
fn a_saved_passenger_tree_loaded_in_peaceful_loses_only_its_hostile_branches() {
    // Each vehicle with, in seat order, a zombie carrying a pig and, where two fit, a cow.
    let zombie = |z: i32| {
        let pig = format!(r#"{{id:"minecraft:pig",UUID:[I;26,3,0,{}]}}"#, z + 1);
        format!(r#"{{id:"minecraft:zombie",UUID:[I;26,3,0,{z}],Passengers:[{pig}]}}"#)
    };
    let vehicles = [
        ("minecraft:oak_boat", 10, true),
        ("minecraft:minecart", 20, false),
        ("minecraft:chicken", 30, true),
        ("minecraft:armor_stand", 40, false),
        // Hostile vehicles: neither the pig nor the cow outlives them.
        ("minecraft:spider", 50, true),
        ("minecraft:ravager", 60, false),
    ];
    let mut all = Vec::new();
    with_chunk(|game, lp| {
        for (kind, n, cow) in vehicles {
            let mut passengers = zombie(n + 1);
            all.extend([n, n + 1, n + 2]);
            if cow {
                let c = n + 3;
                passengers += &format!(r#",{{id:"minecraft:cow",UUID:[I;26,3,0,{c}]}}"#);
                all.push(c);
            }
            let nbt = format!("{{UUID:[I;26,3,0,{n}],Passengers:[{passengers}]}}");
            summon(game, lp, kind, &nbt);
        }
        assert_eq!(unload(game, lp).len(), vehicles.len());
        reload(game, lp);
        assert_eq!(loaded(game, lp, &all), all, "Easy loads the whole trees");
        assert_eq!(riders(game, lp, 10), [11, 13]);

        unload(game, lp);
        game.set_difficulty_forced(lp, PEACEFUL);
        reload(game, lp);
        let left = [10, 13, 20, 30, 33, 40];
        assert_eq!(loaded(game, lp, &all), left);
        assert_eq!(riders(game, lp, 10), [13]);
        assert_eq!(riders(game, lp, 30), [33]);
        for vehicle in [20, 40] {
            assert!(riders(game, lp, vehicle).is_empty());
        }

        game.set_difficulty_forced(lp, EASY);
        assert_eq!(unload(game, lp).len(), 4);
        reload(game, lp);
        assert_eq!(loaded(game, lp, &all), left);
    });
}
