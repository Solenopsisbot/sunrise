//! A piglin's crossbow charge is an item use, its admiring a memory: neither touches the other.
use super::*;
use crate::mobs::piglin::{self, ADMIRE, Activity};
use crate::mobs::{TestMob, sensor_scan_tests::kind, spear_use};
use sunrise_items::equipment::OFFHAND;

/// A piglin with a crossbow in its main hand and `off_hand` in the other, fighting a player.
fn piglin(off_hand: &str) -> TestMob {
    let mut kind = kind();
    let k = std::sync::Arc::make_mut(&mut kind);
    k.id = "minecraft:piglin".into();
    k.species = Species::Piglin;
    let mut m = TestMob::new(1, kind, Vec3::ZERO, 0.0);
    m.extra
        .set_main_hand_stack(Some(ItemStack::new("minecraft:crossbow", 1)));
    m.extra.set_slot_id(OFFHAND, Some(off_hand.into()));
    m.ai.target = Some(Who::Player);
    m
}

/// One tick of the goal in range of the seen target, and what it raised.
fn step(goal: &mut CrossbowAttack, m: &mut TestMob) -> Vec<MobEvent> {
    let mut events = Vec::new();
    goal.load(&mut m.mob, &m.base, &mut m.synced, false, &mut events);
    events
}

fn is_loading_start(events: &[MobEvent]) -> bool {
    matches!(events, [MobEvent::Sound("item.crossbow.loading_start", ..)])
}

#[test]
fn a_piglin_with_a_full_off_hand_charges_in_25_ticks_with_one_loading_start() {
    for off_hand in ["minecraft:shield", "minecraft:stick"] {
        let mut m = piglin(off_hand);
        let mut goal = CrossbowAttack::new(1.0, 8.0);
        let mut expected = m.random.clone();
        assert!(is_loading_start(&step(&mut goal, &mut m)), "{off_hand}");
        for tick in 1..25 {
            assert!(step(&mut goal, &mut m).is_empty(), "{off_hand} {tick}");
            assert_eq!(goal.state, Crossbow::Charging, "{off_hand} {tick}");
            assert!(spear_use::is_using_item(&m), "{off_hand} {tick}");
            assert_eq!(piglin::activity(&m), Activity::Fight, "{off_hand} {tick}");
        }
        assert!(matches!(
            step(&mut goal, &mut m).as_slice(),
            [MobEvent::CrossbowLoad { .. }]
        ));
        assert_eq!(goal.state, Crossbow::Charged);
        assert!(!spear_use::is_using_item(&m) && !m.extra.flag);
        let charged = &m.extra.main_hand_stack().unwrap().data().unwrap().charged;
        assert_eq!(charged.len(), 1);
        // Two draws for the start's pitch, then the attack delay and the end's pitch.
        expected.next_float();
        expected.next_float();
        let delay = 20 + expected.next_int_bound(20).unwrap();
        expected.next_float();
        for _ in 0..delay {
            assert_eq!(goal.state, Crossbow::Charged);
            assert!(step(&mut goal, &mut m).is_empty());
        }
        assert_eq!(goal.state, Crossbow::Ready);
        assert_eq!(m.random.next_float(), expected.next_float());
    }
}

#[test]
fn stopping_the_use_ends_a_shield_bearing_piglins_charge() {
    let mut m = piglin("minecraft:shield");
    let mut goal = CrossbowAttack::new(1.0, 8.0);
    step(&mut goal, &mut m);
    step(&mut goal, &mut m);
    spear_use::stop_using_item(&mut m);
    assert!(!spear_use::is_using_item(&m) && !m.extra.flag);
    assert!(step(&mut goal, &mut m).is_empty());
    assert_eq!(goal.state, Crossbow::Uncharged);
    assert!(is_loading_start(&step(&mut goal, &mut m)));
}

/// `ADMIRING_ITEM` set for 119 ticks is there for 119 brain ticks and finished in the 120th.
#[test]
fn admiring_a_held_ingot_lasts_119_ticks_beside_a_charge() {
    let mut m = piglin("minecraft:gold_ingot");
    let mut goal = CrossbowAttack::new(1.0, 8.0);
    step(&mut goal, &mut m);
    m.extra.piglin.held_admire.set(ADMIRE);
    spear_use::stop_using_item(&mut m);
    let mut events = Vec::new();
    for tick in 1..=119 {
        piglin::tick_held_admire(&mut m.mob, &m.base, &mut events);
        assert!(events.is_empty(), "{tick}");
        assert_eq!(piglin::activity(&m), Activity::Admire, "{tick}");
    }
    step(&mut goal, &mut m);
    step(&mut goal, &mut m);
    assert!(spear_use::is_using_item(&m));
    piglin::tick_held_admire(&mut m.mob, &m.base, &mut events);
    assert!(matches!(
        events.as_slice(),
        [MobEvent::FinishAdmiring { mob: 1 }]
    ));
    assert_eq!(piglin::activity(&m), Activity::Fight);
    assert!(spear_use::is_using_item(&m), "the charge goes on");
}
