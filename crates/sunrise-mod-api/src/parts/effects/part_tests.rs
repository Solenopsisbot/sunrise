use super::super::*;
use crate::*;
use std::sync::Mutex;

type Trace = Arc<Mutex<Vec<(&'static str, f32)>>>;
#[derive(Clone)]
struct Cadence<const PERIOD: i32> {
    package: &'static str,
    trace: Trace,
}
#[mod_api::sunrise_part]
impl<const PERIOD: i32> MobEffectPart for Cadence<PERIOD> {
    fn should_apply_effect_tick_this_tick(
        &self,
        _: &dyn Host,
        event: &mut ShouldApplyEffectTickThisTickEvent,
    ) {
        assert!(!event.apply);
        event.apply = event.tick_count % PERIOD == 0;
    }
    fn apply_effect_tick(&self, _: &mut dyn ServerHost, event: &mut ApplyEffectTickEvent<'_>) {
        assert!(event.has_effect(event.effect));
        self.trace
            .lock()
            .unwrap()
            .push((self.package, event.health));
        event.heal(PERIOD as f32);
        if matches!(
            (self.package, event.amplifier),
            ("owner", 99) | ("other", 100)
        ) {
            event.keep = false;
        }
    }
}
#[mod_api::__subscriptions]
impl<const PERIOD: i32> Hooks for Cadence<PERIOD> {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let effect = r.effect_key("owner:comfort");
        r.mob_effect_part(&effect, self.clone()).unwrap();
    }
}

fn package(id: &str, dependency: Option<DependencyKind>) -> PackageInfo {
    PackageInfo::new(
        id.into(),
        "1".into(),
        PackageKind::Code,
        Side::Both,
        vec![id.into()],
        dependency
            .into_iter()
            .map(|kind| {
                PackageDependency::new(
                    "owner".into(),
                    "*".into(),
                    kind,
                    DependencyOrder::After,
                    Side::Both,
                    None,
                    None,
                )
            })
            .collect(),
    )
}

#[test]
fn optional_effect_parts_skip_only_when_the_package_is_absent() {
    for present in [false, true] {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let mods: Mods = vec![ModEntry::new(
            "behaviour",
            Box::new(Cadence::<3> {
                package: "behaviour",
                trace,
            }),
        )]
        .into();
        let mut packages = vec![package("behaviour", Some(DependencyKind::Optional))];
        if present {
            packages.push(package("owner", None));
        }
        crate::load_state::with_test_package_inventory(packages, || {
            crate::testing::with_mods(mods.clone(), || {
                install_parts(&mods, &crate::parts::tests::rule_schema(), |_| false).unwrap();
                let ids = if present {
                    vec!["owner:comfort"]
                } else {
                    vec![]
                };
                mod_vocab::__private::resolve_effects(ids, |_| present.then_some(0), |_| true)
                    .unwrap();
                mod_vocab::__private::validate_effect_part_owners(
                    |_| present.then_some("owner"),
                    |_| true,
                )
                .unwrap();
                assert_eq!(
                    mod_vocab::__private::effect_key_by_index(0).is_some(),
                    present
                );
            });
        });
    }
}

/// An effect another mod declares in code keeps its optional Parts though no package owns its namespace.
#[test]
fn an_optional_effect_part_on_a_declared_effect_is_kept_without_its_package() {
    crate::load_state::with_test_package_inventory(
        vec![package("behaviour", Some(DependencyKind::Optional))],
        || {
            let mut registrar = PartRegistrar::new("declarer");
            let effect = registrar
                .declare_mob_effect(
                    "owner:comfort",
                    MobEffectDefinition::new(EffectCategory::Beneficial, 0),
                )
                .unwrap();
            registrar.mod_id = "behaviour";
            let part = Arc::new(Cadence::<3> {
                package: "behaviour",
                trace: Arc::new(Mutex::new(Vec::new())),
            });
            registrar
                .attach_mob_effect_part(&effect, "cadence", part)
                .unwrap();
            registrar.skip_absent_effect_parts();
            assert_eq!(registrar.parts.effects["owner:comfort"].len(), 1);
        },
    );
}

/// An optional provider that is listed when the Parts are installed but whose content layer was
/// refused (an opened, refused package) is not admitted: the dependent's Part is dropped. A provider
/// that is admitted and lacks the effect keeps the unknown-effect refusal.
#[test]
fn an_optional_effect_part_of_a_refused_provider_is_dropped_and_an_admitted_one_refused() {
    for admitted in [false, true] {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let mods: Mods = vec![ModEntry::new(
            "behaviour",
            Box::new(Cadence::<3> {
                package: "behaviour",
                trace,
            }),
        )]
        .into();
        let packages = vec![
            package("behaviour", Some(DependencyKind::Optional)),
            package("owner", None),
        ];
        crate::load_state::with_test_package_inventory(packages, || {
            crate::testing::with_mods(mods.clone(), || {
                install_parts(&mods, &crate::parts::tests::rule_schema(), |_| false).unwrap();
                // The provider never registered the effect.
                let resolved = mod_vocab::__private::resolve_effects(
                    [],
                    |_| None,
                    |package| package == "owner" && admitted,
                );
                if admitted {
                    assert_eq!(
                        resolved.unwrap_err(),
                        ["mod behaviour requested unknown effect owner:comfort"]
                    );
                } else {
                    resolved.unwrap();
                    mod_vocab::__private::validate_effect_part_owners(|_| None, |_| false).unwrap();
                }
            });
        });
    }
}

#[test]
fn unknown_required_effects_keep_the_key_resolution_diagnostic() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mods: Mods = vec![ModEntry::new(
        "behaviour",
        Box::new(Cadence::<3> {
            package: "behaviour",
            trace,
        }),
    )]
    .into();
    crate::load_state::with_test_package_inventory(
        vec![package("behaviour", Some(DependencyKind::Required))],
        || {
            crate::testing::with_mods(mods.clone(), || {
                install_parts(&mods, &crate::parts::tests::rule_schema(), |_| false).unwrap();
                assert_eq!(
                    mod_vocab::__private::resolve_effects([], |_| None, |_| true).unwrap_err(),
                    ["mod behaviour requested unknown effect owner:comfort"]
                );
            });
        },
    );
}

#[test]
fn registration_refuses_vanilla_and_duplicate_effect_parts() {
    struct Registration;
    #[mod_api::__subscriptions]
    impl Hooks for Registration {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            let part = || Cadence::<2> {
                package: "owner",
                trace: Arc::new(Mutex::new(Vec::new())),
            };
            let vanilla = r.effect_key("minecraft:poison");
            assert_eq!(
                r.mob_effect_part(&vanilla, part()),
                Err(MobEffectPartError::VanillaEffect { effect: vanilla })
            );
            let custom = r.effect_key("minecraft:comfort");
            r.mob_effect_part(&custom, part()).unwrap();
            assert_eq!(
                r.mob_effect_part(&custom, part()),
                Err(MobEffectPartError::Duplicate {
                    effect: custom,
                    part: std::any::type_name::<Cadence<2>>().into(),
                })
            );
        }
    }
    let errors = super::super::shared::tests::with_builtin_part_registry(
        "minecraft:mob_effect",
        "minecraft:poison",
        || {
            install_parts(
                &[ModEntry::new("owner", Box::new(Registration))],
                &crate::parts::tests::rule_schema(),
                |_| false,
            )
            .unwrap_err()
        },
    );
    assert!(
        errors
            .iter()
            .any(|error| error.contains("minecraft:comfort"))
    );
}

#[test]
fn registration_refuses_malformed_effect_key_distinctly_from_duplicate() {
    struct Registration;
    #[mod_api::__subscriptions]
    impl Hooks for Registration {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            let part = Cadence::<2> {
                package: "owner",
                trace: Arc::new(Mutex::new(Vec::new())),
            };
            let invalid = r.effect_key("Bad Id");
            assert_eq!(
                r.mob_effect_part(&invalid, part),
                Err(MobEffectPartError::InvalidKey { effect: invalid })
            );
        }
    }
    let errors = install_parts(
        &[ModEntry::new("owner", Box::new(Registration))],
        &crate::parts::tests::rule_schema(),
        |_| false,
    )
    .unwrap_err();
    assert_eq!(
        errors,
        [
            "mod owner: invalid registry key \"minecraft:Bad Id\"",
            &format!(
                "mod owner attached {} to an invalid effect key",
                std::any::type_name::<Cadence<2>>()
            ),
        ]
    );
}

fn install(mods: &[ModEntry]) -> EffectKey {
    install_parts(mods, &crate::parts::tests::rule_schema(), |_| false).unwrap();
    mod_vocab::__private::resolve_effects(["owner:comfort"], |_| Some(0), |_| true).unwrap();
    mod_vocab::__private::effect_key_by_index(0).unwrap()
}

#[test]
fn effect_owner_runs_first_even_when_the_dependent_dispatches_first() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mods: Mods = vec![
        // The package resolver can put dependents first (order = "before").
        ModEntry::new(
            "other",
            Box::new(Cadence::<6> {
                package: "other",
                trace: trace.clone(),
            }),
        ),
        ModEntry::new(
            "behaviour",
            Box::new(Cadence::<3> {
                package: "behaviour",
                trace: trace.clone(),
            }),
        ),
        ModEntry::new(
            "owner",
            Box::new(Cadence::<2> {
                package: "owner",
                trace: trace.clone(),
            }),
        ),
    ]
    .into();
    crate::load_state::with_test_package_inventory(
        vec![
            package("owner", None),
            package("behaviour", Some(DependencyKind::Required)),
            package("other", Some(DependencyKind::Required)),
        ],
        || {
            crate::testing::with_mods(mods.clone(), || {
                let effect = install(&mods);
                let active_effects = [effect];
                mod_vocab::__private::validate_effect_part_owners(|_| Some("owner"), |_| true)
                    .unwrap();
                for (ticks, amplifier, expected, expected_trace, expected_keep) in [
                    (1, 0, vec![], vec![], true),
                    (
                        2,
                        0,
                        vec![EffectTickChange::Heal(2.0)],
                        vec![("owner", 10.0)],
                        true,
                    ),
                    (
                        3,
                        0,
                        vec![EffectTickChange::Heal(3.0)],
                        vec![("behaviour", 10.0)],
                        true,
                    ),
                    (
                        6,
                        0,
                        vec![
                            EffectTickChange::Heal(2.0),
                            EffectTickChange::Heal(6.0),
                            EffectTickChange::Heal(3.0),
                        ],
                        vec![("owner", 10.0), ("other", 10.0), ("behaviour", 10.0)],
                        true,
                    ),
                    (
                        6,
                        99,
                        vec![EffectTickChange::Heal(2.0)],
                        vec![("owner", 10.0)],
                        false,
                    ),
                    (
                        6,
                        100,
                        vec![EffectTickChange::Heal(2.0), EffectTickChange::Heal(6.0)],
                        vec![("owner", 10.0), ("other", 10.0)],
                        false,
                    ),
                ] {
                    trace.lock().unwrap().clear();
                    let mut changes = Vec::new();
                    let mut keep = true;
                    let mut world = crate::testing::FakeHost::new();
                    mod_vocab::__private::dispatch_mob_effect_tick(
                        &mut world,
                        ticks,
                        mod_vocab::__private::ApplyEffectTickCall {
                            effect,
                            dimension: "minecraft:overworld",
                            entity: Some(7),
                            amplifier,
                            holder: LivingRef::new(EntityRef::new(
                                WorldEpoch::new(1),
                                EntityId::new(7).unwrap(),
                                Incarnation::ENTITY,
                            )),
                            health: 10.0,
                            max_health: 20.0,
                            food: None,
                            active_effects: &active_effects,
                            changes: &mut changes,
                            keep: &mut keep,
                        },
                    );
                    assert_eq!(changes, expected);
                    assert_eq!(*trace.lock().unwrap(), expected_trace);
                    assert_eq!(keep, expected_keep);
                }
            });
        },
    );
}

#[test]
fn a_removed_dependency_row_cannot_authorize_a_foreign_effect_part() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mods: Mods = vec![ModEntry::new(
        "behaviour",
        Box::new(Cadence::<3> {
            package: "behaviour",
            trace,
        }),
    )]
    .into();
    crate::load_state::with_test_package_inventory(
        vec![
            package("owner", None),
            package("behaviour", Some(DependencyKind::Required)),
        ],
        || {
            // The manifest still declares owner; the effective graph lost that row.
            crate::load_state::with_test_dependencies(Default::default(), || {
                crate::testing::with_mods(mods.clone(), || {
                    install(&mods);
                    let errors = mod_vocab::__private::validate_effect_part_owners(
                        |_| Some("owner"),
                        |_| true,
                    )
                    .unwrap_err();
                    assert_eq!(
                        errors,
                        [format!(
                            "mod behaviour attached {} to effect owner:comfort, declared by package owner; declare owner as a dependency",
                            std::any::type_name::<Cadence<3>>()
                        )]
                    );
                });
            });
        },
    );
}

#[test]
fn on_effect_added_part_runs_owner_first_and_only_after_validation() {
    struct NoHost;
    impl Host for NoHost {}
    crate::impl_host_areas!(NoHost);
    impl ServerHost for NoHost {}
    crate::impl_server_host_areas!(NoHost);

    #[derive(Clone)]
    // Each Part type can attach once to this effect, even across packages.
    struct AddedRecorder<const OWNER: bool>(Arc<Mutex<Vec<(&'static str, i32)>>>);
    #[mod_api::sunrise_part]
    impl<const OWNER: bool> MobEffectPart for AddedRecorder<OWNER> {
        fn on_effect_added(&self, _: &mut dyn ServerHost, event: &mut OnEffectAddedEvent) {
            let package = if OWNER { "owner" } else { "behaviour" };
            self.0.lock().unwrap().push((package, event.amplifier));
        }
    }
    #[mod_api::__subscriptions]
    impl<const OWNER: bool> Hooks for AddedRecorder<OWNER> {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            let effect = r.effect_key("owner:comfort");
            r.mob_effect_part(&effect, self.clone()).unwrap();
        }
    }

    let seen = Arc::new(Mutex::new(Vec::new()));
    let mods: Mods = vec![
        ModEntry::new("behaviour", Box::new(AddedRecorder::<false>(seen.clone()))),
        ModEntry::new("owner", Box::new(AddedRecorder::<true>(seen.clone()))),
    ]
    .into();
    let living = LivingRef::new(EntityRef::new(
        WorldEpoch::new(1),
        EntityId::new(7).unwrap(),
        Incarnation::ENTITY,
    ));
    crate::load_state::with_test_package_inventory(
        vec![
            package("owner", None),
            package("behaviour", Some(DependencyKind::Required)),
        ],
        || {
            crate::testing::with_mods(mods.clone(), || {
                let effect = install(&mods);
                // Before owner validation freezes the table, no MobEffectPart::on_effect_added runs.
                dispatch_on_effect_added(&mut NoHost, effect, living, 1);
                assert!(seen.lock().unwrap().is_empty());

                mod_vocab::__private::validate_effect_part_owners(|_| Some("owner"), |_| true)
                    .unwrap();
                dispatch_on_effect_added(&mut NoHost, effect, living, 2);
                assert_eq!(*seen.lock().unwrap(), vec![("owner", 2), ("behaviour", 2)]);
            });
        },
    );
}

#[test]
fn effect_key_listens_is_scoped_to_each_effect_and_hook() {
    #[derive(Clone)]
    struct CadenceOnly;
    #[mod_api::sunrise_part]
    impl MobEffectPart for CadenceOnly {
        fn should_apply_effect_tick_this_tick(
            &self,
            _: &dyn Host,
            event: &mut ShouldApplyEffectTickThisTickEvent,
        ) {
            event.apply = true;
        }
    }

    #[derive(Clone)]
    struct AddedOnly;
    #[mod_api::sunrise_part]
    impl MobEffectPart for AddedOnly {
        fn on_effect_added(&self, _: &mut dyn ServerHost, _: &mut OnEffectAddedEvent) {}
    }

    struct RegistrarMod(Trace);
    #[mod_api::__subscriptions]
    impl Hooks for RegistrarMod {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            let full = r.effect_key("owner:full");
            r.mob_effect_part(
                &full,
                Cadence::<1> {
                    package: "owner",
                    trace: self.0.clone(),
                },
            )
            .unwrap();
            let cadence_only = r.effect_key("owner:cadence_only");
            r.mob_effect_part(&cadence_only, CadenceOnly).unwrap();
            let added_only = r.effect_key("owner:added_only");
            r.mob_effect_part(&added_only, AddedOnly).unwrap();
        }
    }

    let mods: Mods = vec![ModEntry::new(
        "owner",
        Box::new(RegistrarMod(Arc::new(Mutex::new(Vec::new())))),
    )]
    .into();
    let effects = [
        "owner:full",
        "owner:cadence_only",
        "owner:added_only",
        "other:unsubscribed",
    ];
    crate::load_state::with_test_package_inventory(vec![package("owner", None)], || {
        crate::testing::with_mods(mods.clone(), || {
            install_parts(&mods, &crate::parts::tests::rule_schema(), |_| false).unwrap();
            mod_vocab::__private::resolve_effects(
                effects,
                |id| effects.iter().position(|known| *known == id),
                |_| true,
            )
            .unwrap();
            let full = mod_vocab::__private::effect_key_by_index(0).unwrap();
            let cadence_only = mod_vocab::__private::effect_key_by_index(1).unwrap();
            let added_only = mod_vocab::__private::effect_key_by_index(2).unwrap();
            let unsubscribed = mod_vocab::__private::effect_key_by_index(3).unwrap();

            // Before owner validation freezes the per-effect tables, no effect listens.
            for key in [full, cadence_only, added_only, unsubscribed] {
                assert!(!mod_vocab::__private::effect_key_listens(
                    HookId::ShouldApplyEffectTickThisTick,
                    key,
                ));
                assert!(!mod_vocab::__private::effect_key_listens(
                    HookId::ApplyEffectTick,
                    key,
                ));
                assert!(!mod_vocab::__private::effect_key_listens(
                    HookId::OnEffectAdded,
                    key,
                ));
            }

            mod_vocab::__private::validate_effect_part_owners(
                |id| {
                    if id.starts_with("owner:") {
                        Some("owner")
                    } else {
                        Some("other")
                    }
                },
                |_| true,
            )
            .unwrap();

            assert!(mod_vocab::__private::effect_key_listens(
                HookId::ShouldApplyEffectTickThisTick,
                full,
            ));
            assert!(mod_vocab::__private::effect_key_listens(
                HookId::ApplyEffectTick,
                full,
            ));
            assert!(!mod_vocab::__private::effect_key_listens(
                HookId::OnEffectAdded,
                full,
            ));

            assert!(mod_vocab::__private::effect_key_listens(
                HookId::ShouldApplyEffectTickThisTick,
                cadence_only,
            ));
            assert!(!mod_vocab::__private::effect_key_listens(
                HookId::ApplyEffectTick,
                cadence_only,
            ));
            assert!(!mod_vocab::__private::effect_key_listens(
                HookId::OnEffectAdded,
                cadence_only,
            ));

            assert!(!mod_vocab::__private::effect_key_listens(
                HookId::ShouldApplyEffectTickThisTick,
                added_only,
            ));
            assert!(!mod_vocab::__private::effect_key_listens(
                HookId::ApplyEffectTick,
                added_only,
            ));
            assert!(mod_vocab::__private::effect_key_listens(
                HookId::OnEffectAdded,
                added_only,
            ));

            assert!(!mod_vocab::__private::effect_key_listens(
                HookId::ShouldApplyEffectTickThisTick,
                unsubscribed,
            ));
            assert!(!mod_vocab::__private::effect_key_listens(
                HookId::ApplyEffectTick,
                unsubscribed,
            ));
            assert!(!mod_vocab::__private::effect_key_listens(
                HookId::OnEffectAdded,
                unsubscribed,
            ));
        });
    });
}

#[test]
fn panicking_apply_effect_tick_rolls_back_block_writes_and_keeps_healthy_parts_running() {
    use mod_vocab::__private::game::{BackendMutRefOf, BackendRefOf};
    use std::collections::HashMap;

    const BAD_POS: [i32; 3] = [1, 64, 1];
    const GOOD_POS: [i32; 3] = [2, 64, 2];

    struct JournaledBlockHost {
        level: LevelRef,
        blocks: HashMap<[i32; 3], BlockState>,
        journal: crate::testing::FakeJournal<HashMap<[i32; 3], BlockState>>,
    }

    impl JournaledBlockHost {
        fn new() -> Self {
            Self {
                level: LevelRef::new(WorldEpoch::new(1), DimensionKey::OVERWORLD),
                blocks: HashMap::new(),
                journal: crate::testing::FakeJournal::default(),
            }
        }
    }

    impl Host for JournaledBlockHost {
        fn backend(&self) -> Option<BackendRef<'_>> {
            Some(BackendRef::of(self))
        }
    }
    crate::impl_host_areas!(JournaledBlockHost, except(entities));
    impl crate::prelude::EntitiesHost for JournaledBlockHost {
        fn level(&self, dimension: &str) -> Option<LevelRef> {
            (dimension == "minecraft:overworld").then_some(self.level)
        }
    }
    impl ServerHost for JournaledBlockHost {
        fn backend_mut(&mut self) -> Option<BackendMutRef<'_>> {
            Some(BackendMutRef::of(self))
        }
        fn with_transaction_scope(
            &mut self,
            callback: &mut dyn for<'loan> FnMut(
                &'loan mut dyn ServerHost,
                &'loan TransactionContext,
            ) -> bool,
        ) -> Result<bool, TransactionScopeError> {
            crate::testing::FakeJournal::with_scope(
                self,
                |host| &mut host.journal,
                |host| host.blocks.clone(),
                |host, kept| host.blocks = kept,
                callback,
            )
        }
        fn transaction_matches(&self, tx: Option<&TransactionContext>) -> bool {
            self.journal.matches(tx)
        }
    }
    crate::impl_server_host_areas!(JournaledBlockHost);
    impl Backend for JournaledBlockHost {}
    crate::impl_backend_areas!(JournaledBlockHost, except(level_blocks));
    impl crate::prelude::LevelBlocksBackend for JournaledBlockHost {
        fn level_block_state(&self, level: LevelRef, pos: [i32; 3]) -> Option<BlockState> {
            (level == self.level)
                .then(|| self.blocks.get(&pos).copied())
                .flatten()
        }
    }
    impl BackendMut for JournaledBlockHost {}
    crate::impl_backend_mut_areas!(JournaledBlockHost, except(level_blocks));
    impl crate::prelude::LevelBlocksBackendMut for JournaledBlockHost {
        fn level_set_block(
            &mut self,
            level: LevelRef,
            pos: [i32; 3],
            state: BlockState,
            _: BlockUpdateFlags,
        ) -> Result<bool, LevelWriteError> {
            if level != self.level {
                return Err(LevelWriteError::Stale);
            }
            self.blocks.insert(pos, state);
            Ok(true)
        }
    }

    #[derive(Clone)]
    struct PanickingPart(Arc<Mutex<Option<BlockKey>>>);
    #[mod_api::sunrise_part]
    impl MobEffectPart for PanickingPart {
        fn should_apply_effect_tick_this_tick(
            &self,
            _: &dyn Host,
            event: &mut ShouldApplyEffectTickThisTickEvent,
        ) {
            event.apply = true;
        }
        fn apply_effect_tick(
            &self,
            host: &mut dyn ServerHost,
            event: &mut ApplyEffectTickEvent<'_>,
        ) {
            let state =
                mod_vocab::__private::block_state_from_ordinal(self.0.lock().unwrap().unwrap(), 0);
            let level = host.level(event.dimension).unwrap();
            assert_eq!(
                level.set_block(host, BAD_POS, state, BlockUpdateFlags::NEIGHBORS),
                Ok(true)
            );
            assert_eq!(level.block_state(host, BAD_POS), Some(state));
            event.heal(9.0);
            event.keep = false;
            panic!("intentional effect tick failure");
        }
    }
    #[mod_api::__subscriptions]
    impl Hooks for PanickingPart {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            *self.0.lock().unwrap() = Some(r.block_key("minecraft:stone"));
            let effect = r.effect_key("owner:comfort");
            r.mob_effect_part(&effect, self.clone()).unwrap();
        }
    }

    #[derive(Clone)]
    struct HealthyPart {
        stone: Arc<Mutex<Option<BlockKey>>>,
        runs: Arc<std::sync::atomic::AtomicUsize>,
    }
    #[mod_api::sunrise_part]
    impl MobEffectPart for HealthyPart {
        fn should_apply_effect_tick_this_tick(
            &self,
            _: &dyn Host,
            event: &mut ShouldApplyEffectTickThisTickEvent,
        ) {
            event.apply = true;
        }
        fn apply_effect_tick(
            &self,
            host: &mut dyn ServerHost,
            event: &mut ApplyEffectTickEvent<'_>,
        ) {
            self.runs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let state = mod_vocab::__private::block_state_from_ordinal(
                self.stone.lock().unwrap().unwrap(),
                0,
            );
            let level = host.level(event.dimension).unwrap();
            assert_eq!(
                level.block_state(host, BAD_POS),
                None,
                "panicking Part's block write must roll back before healthy Parts run"
            );
            assert_eq!(
                level.set_block(host, GOOD_POS, state, BlockUpdateFlags::NEIGHBORS),
                Ok(true)
            );
            event.heal(2.0);
        }
    }
    #[mod_api::__subscriptions]
    impl Hooks for HealthyPart {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            let effect = r.effect_key("owner:comfort");
            r.mob_effect_part(&effect, self.clone()).unwrap();
        }
    }

    let stone_key = Arc::new(Mutex::new(None));
    let healthy_runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mods: Mods = vec![
        ModEntry::new("owner", Box::new(PanickingPart(stone_key.clone()))),
        ModEntry::new(
            "behaviour",
            Box::new(HealthyPart {
                stone: stone_key.clone(),
                runs: healthy_runs.clone(),
            }),
        ),
    ]
    .into();
    crate::load_state::with_test_package_inventory(
        vec![
            package("owner", None),
            package("behaviour", Some(DependencyKind::Required)),
        ],
        || {
            crate::testing::with_mods(mods.clone(), || {
                let effect = install(&mods);
                let stone = mod_vocab::__private::block_state_from_ordinal(
                    stone_key.lock().unwrap().unwrap(),
                    0,
                );
                let active_effects = [effect];
                mod_vocab::__private::validate_effect_part_owners(|_| Some("owner"), |_| true)
                    .unwrap();
                let mut host = JournaledBlockHost::new();
                let mut changes = Vec::new();
                let mut keep = true;
                mod_vocab::__private::dispatch_mob_effect_tick(
                    &mut host,
                    1,
                    mod_vocab::__private::ApplyEffectTickCall {
                        effect,
                        dimension: "minecraft:overworld",
                        entity: Some(7),
                        amplifier: 0,
                        holder: LivingRef::new(EntityRef::new(
                            WorldEpoch::new(1),
                            EntityId::new(7).unwrap(),
                            Incarnation::ENTITY,
                        )),
                        health: 10.0,
                        max_health: 20.0,
                        food: None,
                        active_effects: &active_effects,
                        changes: &mut changes,
                        keep: &mut keep,
                    },
                );
                assert_eq!(host.blocks.get(&BAD_POS), None);
                assert_eq!(host.blocks.get(&GOOD_POS), Some(&stone));
                assert_eq!(changes, vec![EffectTickChange::Heal(2.0)]);
                assert!(
                    keep,
                    "panicking Part's keep = false must not cancel continuation"
                );
                assert_eq!(healthy_runs.load(std::sync::atomic::Ordering::Relaxed), 1);
            });
        },
    );
}
