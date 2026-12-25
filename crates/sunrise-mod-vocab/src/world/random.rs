//! The random a mod draws from: one trait for every stream the game lends, and the two owned
//! generators a mod seeds itself.
use sunrise_core::random::{
    LegacyRandom, RandomSource as EngineRandom, WorldgenRandom as EngineWorldgenRandom,
    XoroshiroRandom,
};

/// A stream of random draws, with the names and values of vanilla's `RandomSource`.
///
/// Every stream the game lends a mod is a `&mut dyn RandomSource`, and a draw moves the game's own
/// stream in vanilla's order. A mod seeds its own with [`LegacyRandomSource`] (Java's `Random`) or
/// [`WorldgenRandom`] (the stream world generation draws from).
pub trait RandomSource {
    /// `nextInt()`: any `i32`.
    fn next_int(&mut self) -> i32;
    /// `nextInt(bound)`: an `i32` in `0..bound`. Panics with `"Bound must be positive"` for a
    /// bound below 1, matching vanilla's `IllegalArgumentException`.
    fn next_int_bound(&mut self, bound: i32) -> i32;
    /// `nextLong()`.
    fn next_long(&mut self) -> i64;
    /// `nextBoolean()`.
    fn next_boolean(&mut self) -> bool;
    /// `nextFloat()`: in `[0, 1)`.
    fn next_float(&mut self) -> f32;
    /// `nextDouble()`: in `[0, 1)`.
    fn next_double(&mut self) -> f64;
    /// `nextGaussian()`: normally distributed, mean 0 and deviation 1. The stream keeps the
    /// second value of each pair for its next call, as vanilla's does.
    fn next_gaussian(&mut self) -> f64;
    /// `Mth.randomBetweenInclusive(random, min, max)`: an `i32` in `min..=max`, drawn as
    /// `next_int_bound(max - min + 1) + min`. For `max < min` it returns `min` without drawing,
    /// where vanilla throws. The arithmetic wraps rather than panics.
    ///
    /// Computed in the mod: drawn through `next_int_bound`, never asked of the game by itself.
    fn next_int_between_inclusive(&mut self, min: i32, max: i32) -> i32 {
        if max < min {
            return min;
        }
        self.next_int_bound(max.wrapping_sub(min).wrapping_add(1))
            .wrapping_add(min)
    }
    /// `nextInt(origin, bound)`: an `i32` in `origin..bound`, drawn as
    /// `next_int_bound(bound - origin) + origin`. For `bound <= origin` it returns `origin`
    /// without drawing, where vanilla throws. The arithmetic wraps rather than panics.
    ///
    /// Computed in the mod: drawn through `next_int_bound`, never asked of the game by itself.
    fn next_int_range(&mut self, origin: i32, bound: i32) -> i32 {
        if origin >= bound {
            return origin;
        }
        self.next_int_bound(bound.wrapping_sub(origin))
            .wrapping_add(origin)
    }
}

/// A one-shot request from `with_random`, scoped to the call on the caller's stack.
/// A level host can run it with the live stream or decline by returning without running it.
// no wire: the callback is borrowed from the caller's stack.
// exhaustive: only the scoped adapter can construct a request.
pub struct RandomDraw<'a>(&'a mut dyn FnMut(&mut dyn RandomSource));

impl RandomDraw<'_> {
    /// Consume this request, lending `random` directly for the closure's duration. Draws
    /// advance the live stream as vanilla `Level.getRandom()` does and are not rolled back
    /// on panic/unwind or transaction abort.
    pub fn run(self, random: &mut dyn RandomSource) {
        (self.0)(random);
    }
}

/// A mutable host that can lend a level's live `Level.getRandom` stream on its logical side
/// (`ServerHost`, `ClientHost`, or `HostSide`).
// no wire: a compile-time bound on `LevelRef::with_random`'s host argument; it only picks the
// side's backend and never crosses.
pub trait LevelRandomAccess {
    /// Borrows the active hook host for the duration of a level random draw.
    fn level_random_host(&mut self) -> crate::HostSide<'_>;
}

impl<H: crate::ServerHost> LevelRandomAccess for H {
    fn level_random_host(&mut self) -> crate::HostSide<'_> {
        crate::HostSide::Server(self)
    }
}

impl LevelRandomAccess for dyn crate::ServerHost + '_ {
    fn level_random_host(&mut self) -> crate::HostSide<'_> {
        crate::HostSide::Server(self)
    }
}

impl LevelRandomAccess for dyn crate::ClientHost + '_ {
    fn level_random_host(&mut self) -> crate::HostSide<'_> {
        crate::HostSide::Client(self)
    }
}

impl LevelRandomAccess for crate::HostSide<'_> {
    fn level_random_host(&mut self) -> crate::HostSide<'_> {
        self.reborrow()
    }
}

pub(crate) fn with_random_draw<T>(
    draw: impl FnOnce(&mut dyn RandomSource) -> T,
    lend: impl FnOnce(RandomDraw<'_>),
) -> Option<T> {
    let mut draw = Some(draw);
    let mut result = None;
    lend(RandomDraw(&mut |random| {
        result = draw.take().map(|draw| draw(random));
    }));
    result
}

/// Vanilla's `LegacyRandomSource`: the generator Java's `Random` is, seeded by the mod.
///
/// Own one of these if you choose the seed. It draws independently of the level's live
/// stream. Two sources with the same seed draw the same values. Its Wire form carries its
/// own 48-bit state and cached Gaussian.
#[derive(Clone, Debug, sunrise_mod_api_macros::Wire)]
#[wire(via = (u64, Option<f64>))]
// exhaustive: its one field is private, so mods cannot build or destructure it
pub struct LegacyRandomSource(LegacyRandom);

impl LegacyRandomSource {
    /// A source seeded as `new LegacyRandomSource(seed)` is.
    pub fn new(seed: i64) -> Self {
        Self(LegacyRandom::new(seed))
    }
    /// `setSeed(seed)`: restart the stream from `seed`, dropping any cached gaussian.
    pub fn set_seed(&mut self, seed: i64) {
        EngineRandom::set_seed(&mut self.0, seed);
    }
}

/// The whole generator: its 48-bit state and the cached second gaussian, the pair the Wire form
/// carries.
impl From<&LegacyRandomSource> for (u64, Option<f64>) {
    fn from(source: &LegacyRandomSource) -> Self {
        Self::from(&source.0)
    }
}

impl From<(u64, Option<f64>)> for LegacyRandomSource {
    fn from(state: (u64, Option<f64>)) -> Self {
        Self(LegacyRandom::from(state))
    }
}

impl RandomSource for LegacyRandomSource {
    fn next_int(&mut self) -> i32 {
        BorrowedRandom(&mut self.0).next_int()
    }
    fn next_int_bound(&mut self, bound: i32) -> i32 {
        BorrowedRandom(&mut self.0).next_int_bound(bound)
    }
    fn next_long(&mut self) -> i64 {
        BorrowedRandom(&mut self.0).next_long()
    }
    fn next_boolean(&mut self) -> bool {
        BorrowedRandom(&mut self.0).next_boolean()
    }
    fn next_float(&mut self) -> f32 {
        BorrowedRandom(&mut self.0).next_float()
    }
    fn next_double(&mut self) -> f64 {
        BorrowedRandom(&mut self.0).next_double()
    }
    fn next_gaussian(&mut self) -> f64 {
        BorrowedRandom(&mut self.0).next_gaussian()
    }
}

/// Vanilla's `WorldgenRandom` over a `XoroshiroRandomSource`: the Xoroshiro128++ stream the
/// game's world generation draws from.
///
/// A generator, a placement and a structure start all run on this generator, re-seeded per
/// chunk with [`set_decoration_seed`](Self::set_decoration_seed). Own one to reproduce that
/// stream draw for draw; seeding a [`LegacyRandomSource`] from the same number gives a
/// different sequence. It draws through the same [`RandomSource`] trait as every stream the
/// game lends, so import that trait to call the draws on the concrete type.
///
/// The generator and its draws are the engine's own, so the values and the order the game
/// draws them in are the ones this one produces.
#[derive(Clone, Debug)]
// no wire: a mod owns it and draws from it. It never crosses to the game or to another mod:
// a hook that takes a random lends its own stream as a `&mut dyn RandomSource` instead.
pub struct WorldgenRandom(EngineWorldgenRandom<XoroshiroRandom>);

impl WorldgenRandom {
    /// `new WorldgenRandom(new XoroshiroRandomSource(seed))`.
    pub fn new(seed: i64) -> Self {
        Self(EngineWorldgenRandom::new(XoroshiroRandom::new(seed)))
    }
    /// `new WorldgenRandom(new XoroshiroRandomSource(RandomSupport.generateUniqueSeed()))`:
    /// a seed no other call hands out.
    ///
    /// The mod side keeps a uniquifier of its own, so taking a seed here neither reads nor moves
    /// the count the game's own unseeded randoms come from. It steps as vanilla's does, from the
    /// same start, but leaves out vanilla's `System.nanoTime()`, which a WebAssembly mod cannot
    /// read: the same calls give the same seeds on both build targets, run after run.
    pub fn unique() -> Self {
        Self::new(next_unique_seed())
    }
    /// `WorldgenRandom.setDecorationSeed(levelSeed, chunkX, chunkZ)`: reseed for the chunk at
    /// `chunkX` and `chunkZ` of the level whose seed is `levelSeed` (read it as
    /// [`LevelRef::seed`](crate::LevelRef::seed) does), as a decoration pass does before it
    /// places that chunk's features. Answers the decoration seed vanilla answers, the mixed
    /// number [`set_feature_seed`](Self::set_feature_seed) takes. Two generators
    /// decoration-seeded for the same level and chunk draw the same values.
    pub fn set_decoration_seed(&mut self, level_seed: i64, chunk_x: i32, chunk_z: i32) -> i64 {
        self.0.set_decoration_seed(level_seed, chunk_x, chunk_z)
    }
    /// `WorldgenRandom.setFeatureSeed(decorationSeed, index, step)`: reseed for one feature of a
    /// chunk's decoration, `index` being the feature's index in that step and `step` the step's
    /// number, as a decoration pass does before it places each feature of the chunk it just
    /// decoration-seeded. `decorationSeed` is what
    /// [`set_decoration_seed`](Self::set_decoration_seed) answered.
    pub fn set_feature_seed(&mut self, decoration_seed: i64, index: i32, step: i32) {
        self.0.set_feature_seed(decoration_seed, index, step);
    }
}

impl RandomSource for WorldgenRandom {
    fn next_int(&mut self) -> i32 {
        EngineRandom::next_int(&mut self.0)
    }
    fn next_int_bound(&mut self, bound: i32) -> i32 {
        EngineRandom::next_int_bound(&mut self.0, bound)
            .unwrap_or_else(|_| panic!("Bound must be positive"))
    }
    fn next_long(&mut self) -> i64 {
        EngineRandom::next_long(&mut self.0)
    }
    fn next_boolean(&mut self) -> bool {
        EngineRandom::next_boolean(&mut self.0)
    }
    fn next_float(&mut self) -> f32 {
        EngineRandom::next_float(&mut self.0)
    }
    fn next_double(&mut self) -> f64 {
        EngineRandom::next_double(&mut self.0)
    }
    fn next_gaussian(&mut self) -> f64 {
        EngineRandom::next_gaussian(&mut self.0)
    }
}

/// `RandomSupport.SEED_UNIQUIFIER`'s start and step.
const UNIQUIFIER_START: i64 = 8_682_522_807_148_012;
const UNIQUIFIER_STEP: i64 = 1_181_783_497_276_652_981;

/// The mod side's count for [`WorldgenRandom::unique`], kept apart from the game's so a mod's
/// generator never moves the seeds the game's own unseeded randoms take theirs from.
static UNIQUIFIER: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(UNIQUIFIER_START);

fn next_unique_seed() -> i64 {
    use std::sync::atomic::Ordering;
    let mut current = UNIQUIFIER.load(Ordering::Relaxed);
    loop {
        let next = current.wrapping_mul(UNIQUIFIER_STEP);
        match UNIQUIFIER.compare_exchange(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(seen) => current = seen,
        }
    }
}

// no wire: borrowed RNG adapter used only when crossing into a native callback.
// hidden: the renderer lends its provider RNG through the native callback.
#[doc(hidden)]
// exhaustive: a game-only adapter around the precise engine RNG loan.
pub struct BorrowedRandom<'a, R: EngineRandom = LegacyRandom>(pub &'a mut R);
impl<R: EngineRandom> RandomSource for BorrowedRandom<'_, R> {
    fn next_int(&mut self) -> i32 {
        EngineRandom::next_int(self.0)
    }
    fn next_int_bound(&mut self, bound: i32) -> i32 {
        EngineRandom::next_int_bound(self.0, bound)
            .unwrap_or_else(|_| panic!("Bound must be positive"))
    }
    fn next_long(&mut self) -> i64 {
        EngineRandom::next_long(self.0)
    }
    fn next_boolean(&mut self) -> bool {
        EngineRandom::next_boolean(self.0)
    }
    fn next_float(&mut self) -> f32 {
        EngineRandom::next_float(self.0)
    }
    fn next_double(&mut self) -> f64 {
        EngineRandom::next_double(self.0)
    }
    fn next_gaussian(&mut self) -> f64 {
        EngineRandom::next_gaussian(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{Reader, Writer};
    use crate::{BlockEntityRef, Compound, LevelHost, LevelRandomHost};

    #[test]
    fn a_host_without_a_stream_declines_without_running_the_draw() {
        struct Empty;
        impl LevelHost for Empty {
            fn block_entity_data(&self, _: BlockEntityRef) -> Option<Compound> {
                None
            }
        }
        impl LevelRandomHost for Empty {}

        let host: &mut dyn LevelRandomHost = &mut Empty;
        let mut called = false;
        assert_eq!(host.with_random(|_| called = true), None);
        assert!(!called);
    }

    #[test]
    #[should_panic(expected = "Bound must be positive")]
    fn a_bound_below_one_panics_like_vanilla() {
        let mut source = LegacyRandomSource::new(7);
        let random: &mut dyn RandomSource = &mut source;
        random.next_int_bound(0);
    }

    #[test]
    fn draws_through_the_trait_object_are_the_engine_sequence() {
        let mut source = LegacyRandomSource::new(0x5eed);
        let random: &mut dyn RandomSource = &mut source;
        let mut engine = LegacyRandom::new(0x5eed);
        assert_eq!(random.next_int(), EngineRandom::next_int(&mut engine));
        assert_eq!(
            random.next_int_bound(100),
            EngineRandom::next_int_bound(&mut engine, 100).unwrap()
        );
        assert_eq!(random.next_long(), EngineRandom::next_long(&mut engine));
        assert_eq!(
            random.next_boolean(),
            EngineRandom::next_boolean(&mut engine)
        );
        assert_eq!(random.next_float(), EngineRandom::next_float(&mut engine));
        assert_eq!(random.next_double(), EngineRandom::next_double(&mut engine));
        assert_eq!(
            random.next_gaussian(),
            EngineRandom::next_gaussian(&mut engine)
        );
        assert_eq!(
            random.next_gaussian(),
            EngineRandom::next_gaussian(&mut engine)
        );
    }

    #[test]
    fn range_helpers_follow_vanilla_and_answer_for_empty_ranges() {
        let mut a = LegacyRandomSource::new(3);
        let mut b = LegacyRandomSource::new(3);
        assert_eq!(
            a.next_int_between_inclusive(-4, 5),
            b.next_int_bound(10) - 4
        );
        assert_eq!(a.next_int_range(10, 20), b.next_int_bound(10) + 10);
        // Empty ranges answer the lower end and draw nothing.
        assert_eq!(a.next_int_between_inclusive(5, 4), 5);
        assert_eq!(a.next_int_between_inclusive(i32::MAX, i32::MIN), i32::MAX);
        assert_eq!(a.next_int_range(8, 8), 8);
        assert_eq!(a.next_int_range(9, -9), 9);
        assert_eq!(a.next_long(), b.next_long());
    }

    #[test]
    #[should_panic(expected = "Bound must be positive")]
    fn a_range_with_an_overflowing_bound_panics_like_vanilla() {
        let mut source = LegacyRandomSource::new(3);
        source.next_int_range(i32::MIN, i32::MAX);
    }

    /// Vanilla's `new WorldgenRandom(new XoroshiroRandomSource(42))` draws; the expected values
    /// come from vanilla's Xoroshiro128++ seeding and its bit-sampling adapter, computed outside
    /// this crate, so a change to the stream this hands a mod shows up here.
    #[test]
    fn the_worldgen_stream_draws_vanillas_xoroshiro_values() {
        let mut source = WorldgenRandom::new(42);
        let random: &mut dyn RandomSource = &mut source;
        assert_eq!(random.next_int(), -1_093_360_684);
        assert_eq!(random.next_int_bound(1000), 973);
        assert_eq!(random.next_long(), -7_542_733_517_267_348_717);
        assert!(!random.next_boolean());
        assert_eq!(random.next_float(), f32::from_bits(0x3f25_e803));
        assert_eq!(random.next_double(), 0.448_829_998_651_285_8);
    }

    #[test]
    #[should_panic(expected = "Bound must be positive")]
    fn a_worldgen_bound_below_one_panics_like_vanilla() {
        let mut source = WorldgenRandom::new(7);
        let random: &mut dyn RandomSource = &mut source;
        random.next_int_bound(0);
    }

    /// Vanilla's `setDecorationSeed(1234, 5, -7)` mixes the level seed with two odd longs it
    /// draws, answers that number and reseeds; the seed and the draws that follow are vanilla's,
    /// computed from its algorithm outside this crate.
    #[test]
    fn decoration_seeding_answers_vanillas_seed_and_reseeds() {
        let mut source = WorldgenRandom::new(0);
        assert_eq!(
            source.set_decoration_seed(1234, 5, -7),
            -2_533_189_736_416_056_300
        );
        assert_eq!(source.next_long(), -50_941_414_902_489_611);
        assert_eq!(source.next_int(), -43_138_325);
    }

    /// Vanilla's `setFeatureSeed(1234, 7, 2)` reseeds from the level seed, the index and the
    /// step alone; the draws that follow are vanilla's, computed from its algorithm outside this
    /// crate.
    #[test]
    fn feature_seeding_reseeds_one_feature_of_a_step() {
        let mut source = WorldgenRandom::new(0);
        source.set_feature_seed(1234, 7, 2);
        assert_eq!(source.next_long(), 7_438_979_201_250_305_081);
        assert_eq!(source.next_int(), 640_441_180);
    }

    /// `unique()` takes a seed no other call hands out, so generators built side by side never
    /// draw the same stream.
    #[test]
    fn unique_seeds_do_not_repeat() {
        let first: std::collections::HashSet<i64> = (0..64)
            .map(|_| WorldgenRandom::unique().next_long())
            .collect();
        assert_eq!(first.len(), 64);
    }

    #[test]
    fn the_owned_source_crosses_wire_as_seed_and_gaussian() {
        let mut source = LegacyRandomSource::new(11);
        source.next_gaussian();
        let state = <(u64, Option<f64>)>::from(&source);
        assert!(state.1.is_some());
        let mut tuple = Writer::new();
        tuple.put(&state);
        let mut out = Writer::new();
        out.put(&source);
        assert_eq!(out.bytes(), tuple.bytes());
        let mut back: LegacyRandomSource = Reader::decode(out.bytes()).unwrap();
        assert_eq!(back.next_gaussian(), source.next_gaussian());
        assert_eq!(back.next_long(), source.next_long());
    }

    #[test]
    fn level_ref_with_random_routes_to_server_client_and_host_side() {
        use crate::{
            BackendMut, BackendMutRef, ClientBackendMut, ClientBackendMutRef, ClientHost,
            DimensionKey, Host, HostSide, LevelRef, ServerHost, WorldEpoch,
        };

        struct DualStub {
            active: LevelRef,
            server: LegacyRandomSource,
            client: LegacyRandomSource,
        }
        impl Host for DualStub {}
        crate::impl_host_areas!(DualStub);
        impl ServerHost for DualStub {
            fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
                Some(BackendMutRef::of(self))
            }
        }
        crate::impl_server_host_areas!(DualStub);
        impl BackendMut for DualStub {}
        crate::impl_backend_mut_areas!(DualStub, except(level_ticking));
        impl crate::prelude::LevelTickingBackendMut for DualStub {
            fn with_level_random(&mut self, level: LevelRef, draw: RandomDraw<'_>) {
                if level == self.active {
                    draw.run(&mut self.server);
                }
            }
        }
        impl ClientHost for DualStub {
            fn client_backend_mut(&mut self) -> Option<ClientBackendMutRef<'_>> {
                Some(ClientBackendMutRef::of(self))
            }
        }
        crate::impl_client_host_areas!(DualStub);
        impl ClientBackendMut for DualStub {}
        crate::impl_client_backend_mut_areas!(DualStub, except(level_ticking));
        impl crate::prelude::LevelTickingClientBackendMut for DualStub {
            fn with_level_random(&mut self, level: LevelRef, draw: RandomDraw<'_>) {
                if level == self.active {
                    draw.run(&mut self.client);
                }
            }
        }

        let active = LevelRef::new(WorldEpoch::new(1), DimensionKey(0));
        let stale = LevelRef::new(WorldEpoch::new(2), DimensionKey(0));
        let mut stub = DualStub {
            active,
            server: LegacyRandomSource::new(101),
            client: LegacyRandomSource::new(202),
        };
        let mut expected_server = LegacyRandom::new(101);
        let mut expected_client = LegacyRandom::new(202);

        // ClientHost draws from the client stream only.
        {
            let host: &mut dyn ClientHost = &mut stub;
            assert_eq!(
                active.with_random(host, |r| r.next_float()),
                Some(EngineRandom::next_float(&mut expected_client))
            );
            assert_eq!(
                stale.with_random(host, |_| panic!("stale level lent")),
                None
            );
        }
        // ServerHost draws from the server stream only.
        {
            let host: &mut dyn ServerHost = &mut stub;
            assert_eq!(
                active.with_random(host, |r| r.next_long()),
                Some(EngineRandom::next_long(&mut expected_server))
            );
        }
        // HostSide dispatches to whichever side is active.
        {
            let mut side = HostSide::Client(&mut stub);
            assert_eq!(
                active.with_random(&mut side, |r| r.next_long()),
                Some(EngineRandom::next_long(&mut expected_client))
            );
        }
        {
            let mut side = HostSide::Server(&mut stub);
            assert_eq!(
                active.with_random(&mut side, |r| r.next_int()),
                Some(EngineRandom::next_int(&mut expected_server))
            );
        }

        // A client host with no backend declines without running the closure.
        struct NoBackendClient;
        impl Host for NoBackendClient {}
        crate::impl_host_areas!(NoBackendClient);
        impl ClientHost for NoBackendClient {}
        crate::impl_client_host_areas!(NoBackendClient);
        let mut empty = NoBackendClient;
        let host: &mut dyn ClientHost = &mut empty;
        let mut ran = false;
        assert_eq!(active.with_random(host, |_| ran = true), None);
        assert!(!ran);
    }
}
