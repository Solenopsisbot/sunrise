use super::*;
use crate::{HostTransaction, testing::FakeHost};
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

/// A mod's own buffer of a capacity, shared with the test to read back.
#[derive(Clone)]
struct Buffer(Arc<AtomicU32>, u32);
impl Buffer {
    fn new(held: u32, capacity: u32) -> Self {
        Self(Arc::new(AtomicU32::new(held)), capacity)
    }
    fn held(&self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }
}
impl EnergyHandler for Buffer {
    fn amount(&self, _: &mut dyn ServerHost) -> u64 {
        u64::from(self.held())
    }
    fn capacity(&self, _: &mut dyn ServerHost) -> u64 {
        u64::from(self.1)
    }
    fn insert(
        &self,
        _: &mut dyn ServerHost,
        _: &TransactionContext,
        amount: u32,
    ) -> Result<u32, TransactionError<Overanswered>> {
        let went = amount.min(self.1 - self.held());
        self.0.fetch_add(went, Ordering::Relaxed);
        Ok(went)
    }
    fn extract(
        &self,
        _: &mut dyn ServerHost,
        _: &TransactionContext,
        amount: u32,
    ) -> Result<u32, TransactionError<Overanswered>> {
        let came = amount.min(self.held());
        self.0.fetch_sub(came, Ordering::Relaxed);
        Ok(came)
    }
}

fn capability(handler: impl EnergyHandler + 'static) -> Capability<dyn EnergyHandler> {
    Capability {
        handler: Box::new(handler),
        owner: None,
    }
}

#[test]
fn a_limiting_handler_passes_at_most_its_limit_per_call() {
    let buffer = Buffer::new(0, 100);
    let limited = LimitingEnergyHandler::new(Box::new(buffer.clone()), 10, 0);
    let mut fake = FakeHost::new();
    let host: &mut dyn ServerHost = &mut fake;
    let went = host.transaction(|host, tx| limited.insert(host, tx, 50));
    assert_eq!(went, Ok(10));
    assert_eq!(buffer.held(), 10);
    let came = host.transaction(|host, tx| limited.extract(host, tx, 5));
    assert_eq!(came, Ok(0));
}

#[test]
fn moving_from_an_infinite_source_fills_the_target_and_leaves_the_source_endless() {
    let buffer = Buffer::new(0, 64);
    let source = capability(InfiniteEnergyHandler);
    let target = capability(buffer.clone());
    let mut fake = FakeHost::new();
    let host: &mut dyn ServerHost = &mut fake;
    // The buffer isn't journaled, so ask only what it takes: a partial take would be undone and
    // retried, and the retry would find it already full.
    let moved = host.transaction(|host, tx| move_energy(host, &source, &target, 64, tx));
    assert_eq!(moved, Ok(64));
    assert_eq!(buffer.held(), 64);
    assert!(target.is_full(host));
    assert_eq!(source.amount(host), u64::MAX);
    assert_eq!(source.amount_int(host), i32::MAX);
    assert_eq!(source.capacity(host), u64::MAX);
    assert_eq!(source.capacity_int(host), i32::MAX);
}

#[test]
fn the_comparator_reads_0_empty_15_full_and_vanillas_steps_between() {
    let mut fake = FakeHost::new();
    let host: &mut dyn ServerHost = &mut fake;
    let signal = |host: &mut dyn ServerHost, held| {
        capability(Buffer::new(held, 100)).comparator_signal(host)
    };
    assert_eq!(signal(&mut *host, 0), 0);
    assert_eq!(signal(&mut *host, 100), 15);
    // 1 + floor(14 * 50 / 100).
    assert_eq!(signal(&mut *host, 50), 8);
    assert_eq!(signal(&mut *host, 1), 1);
}

#[test]
fn an_ancestor_context_does_not_reach_energy_providers() {
    let source = capability(InfiniteEnergyHandler);
    let buffer = Buffer::new(0, 64);
    let target = capability(buffer.clone());
    let mut fake = FakeHost::new();
    fake.transaction(|host, outer| {
        host.transaction(|host, inner| {
            assert_eq!(
                move_energy(host, &source, &target, 16, outer),
                Err(TransactionError::InvalidContext)
            );
            assert_eq!(
                target.insert(host, outer, 32),
                Err(TransactionError::InvalidContext)
            );
            assert_eq!(
                target.extract(host, outer, 32),
                Err(TransactionError::InvalidContext)
            );
            assert_eq!(buffer.held(), 0);
            assert_eq!(target.insert(host, inner, 16), Ok(16));
            Ok::<_, ()>(())
        })
        .unwrap();
        Ok::<_, ()>(())
    })
    .unwrap();
    assert_eq!(buffer.held(), 16);
}

#[test]
fn wide_energy_reads_preserve_64bit_totals_clamp_int_queries_and_avoid_signal_overflow() {
    struct WideBattery {
        held: u64,
        capacity: u64,
    }
    impl EnergyHandler for WideBattery {
        fn amount(&self, _: &mut dyn ServerHost) -> u64 {
            self.held
        }
        fn capacity(&self, _: &mut dyn ServerHost) -> u64 {
            self.capacity
        }
        fn insert(
            &self,
            _: &mut dyn ServerHost,
            _: &TransactionContext,
            _: u32,
        ) -> Result<u32, TransactionError<Overanswered>> {
            Ok(0)
        }
        fn extract(
            &self,
            _: &mut dyn ServerHost,
            _: &TransactionContext,
            _: u32,
        ) -> Result<u32, TransactionError<Overanswered>> {
            Ok(0)
        }
    }

    let mut fake = FakeHost::new();
    let host: &mut dyn ServerHost = &mut fake;
    let half_max = u64::MAX / 2;
    let wide = capability(WideBattery {
        held: half_max,
        capacity: u64::MAX,
    });
    assert_eq!(wide.amount(host), half_max);
    assert_eq!(wide.capacity(host), u64::MAX);
    assert_eq!(wide.amount_int(host), i32::MAX);
    assert_eq!(wide.capacity_int(host), i32::MAX);
    assert!(!wide.is_full(host));
    // 1 + floor(14 * (u64::MAX / 2) / u64::MAX) == 1 + 6 == 7 (just under 50%).
    assert_eq!(wide.comparator_signal(host), 7);

    let full = capability(WideBattery {
        held: u64::MAX,
        capacity: u64::MAX,
    });
    assert!(full.is_full(host));
    assert_eq!(full.comparator_signal(host), 15);

    let limited = LimitingEnergyHandler::new(
        Box::new(WideBattery {
            held: 5_000_000_000,
            capacity: 10_000_000_000,
        }),
        100,
        100,
    );
    assert_eq!(limited.amount(host), 5_000_000_000);
    assert_eq!(limited.capacity(host), 10_000_000_000);
    assert_eq!(limited.amount_int(host), i32::MAX);
    assert_eq!(limited.capacity_int(host), i32::MAX);
    assert_eq!((&limited as &dyn EnergyHandler).comparator_signal(host), 8);
}
