use crate::prelude::BlockEntitiesHost;
use crate::testing::FakeHost;
use crate::{BlockEntityDataError, BlockEntityError, BlockEntityRef, LevelRef};

/// Installs one machine type in this thread's Parts table, so `FakeBlockEntity::of_type` finds it.
fn install_machine_type() {
    let mut requests = sunrise_mod_runtime::registry_keys::Requests::default();
    requests
        .block_entity_types
        .request("test", "test:machine")
        .unwrap();
    crate::parts::install_input(crate::parts::installation::InstalledInput {
        registry_keys: requests,
        ..Default::default()
    });
}

/// A machine of the installed test type at `pos`, and its handle.
fn machine(host: &mut FakeHost, pos: [i32; 3]) -> (LevelRef, BlockEntityRef) {
    let level = host.level.level();
    host.level.block_entity(pos).of_type("test:machine");
    let machine = host.block_entity(level, pos).unwrap();
    (level, machine)
}

#[test]
fn a_sized_data_vector_is_what_the_menu_reads_back() {
    install_machine_type();
    let mut host = FakeHost::new();
    let (_, machine) = machine(&mut host, [0, 64, 0]);
    assert_eq!(machine.data_slots(&host), Some(vec![]));
    assert_eq!(
        machine.set_data_slots(&mut host, vec![1, -80_000, i32::MAX]),
        Ok(true)
    );
    assert_eq!(machine.data_slots(&host), Some(vec![1, -80_000, i32::MAX]));
}

#[test]
fn a_single_write_refuses_an_absent_index_and_an_equal_value() {
    install_machine_type();
    let mut host = FakeHost::new();
    let (_, machine) = machine(&mut host, [0, 64, 0]);
    assert_eq!(machine.set_data_slots(&mut host, vec![7]), Ok(true));
    assert_eq!(machine.set_data_slot(&mut host, 1, 9), Ok(false));
    assert_eq!(machine.set_data_slot(&mut host, 0, 7), Ok(false));
    assert_eq!(machine.data_slots(&host), Some(vec![7]));
    assert_eq!(machine.set_data_slot(&mut host, 0, -3), Ok(true));
    assert_eq!(machine.data_slots(&host), Some(vec![-3]));
}

#[test]
fn an_aborted_transaction_puts_the_data_vector_back() {
    install_machine_type();
    let mut host = FakeHost::new();
    let (_, machine) = machine(&mut host, [0, 64, 0]);
    assert_eq!(machine.set_data_slots(&mut host, vec![1]), Ok(true));

    host.with_test_transaction(|host, _| {
        assert_eq!(machine.set_data_slots(host, vec![10, 20]), Ok(true));
        assert_eq!(machine.set_data_slot(host, 1, 99), Ok(true));
        (false, ())
    });

    assert_eq!(machine.data_slots(&host), Some(vec![1]));
}

#[test]
fn a_removed_resident_leaves_its_handle_stale() {
    install_machine_type();
    let mut host = FakeHost::new();
    let (level, machine) = machine(&mut host, [0, 64, 0]);
    assert_eq!(machine.set_data_slots(&mut host, vec![4]), Ok(true));
    host.level.remove_block_entity([0, 64, 0]).unwrap();

    assert_eq!(machine.data_slots(&host), None);
    assert_eq!(
        machine.set_data_slot(&mut host, 0, 5),
        Err(BlockEntityError::Stale)
    );
    assert_eq!(
        machine.set_data_slots(&mut host, vec![5]),
        Err(BlockEntityDataError::Stale)
    );

    // The replacement at the same position is a new resident, empty as the game's is at creation.
    host.level.block_entity([0, 64, 0]).of_type("test:machine");
    assert_eq!(machine.data_slots(&host), None);
    let replacement = host.block_entity(level, [0, 64, 0]).unwrap();
    assert_eq!(replacement.data_slots(&host), Some(vec![]));
}

#[test]
fn a_vanilla_resident_has_no_menu_data() {
    let mut host = FakeHost::new();
    let level = host.level.level();
    host.level.block_entity([0, 64, 0]);
    let vanilla = host.block_entity(level, [0, 64, 0]).unwrap();

    assert_eq!(vanilla.data_slots(&host), None);
    assert_eq!(vanilla.set_data_slot(&mut host, 0, 1), Ok(false));
    assert_eq!(
        vanilla.set_data_slots(&mut host, vec![1]),
        Err(BlockEntityDataError::Unavailable)
    );
    assert!(
        host.level
            .block_entity_at([0, 64, 0])
            .unwrap()
            .data()
            .is_empty()
    );
}

#[test]
fn a_tick_writes_only_the_slots_that_moved() {
    install_machine_type();
    let mut host = FakeHost::new();
    let level = host.level.level();
    // Sized from the saved progress at load, then written slot by slot as a tick does.
    host.level
        .block_entity([0, 64, 0])
        .of_type("test:machine")
        .with_data(&[5, 0, 0]);
    let machine = host.block_entity(level, [0, 64, 0]).unwrap();
    assert_eq!(machine.data_slots(&host), Some(vec![5, 0, 0]));

    assert_eq!(machine.set_data_slot(&mut host, 0, 6), Ok(true));
    assert_eq!(machine.set_data_slot(&mut host, 1, 0), Ok(false));
    assert_eq!(machine.set_data_slot(&mut host, 2, 1), Ok(true));

    assert_eq!(machine.data_slots(&host), Some(vec![6, 0, 1]));
}
