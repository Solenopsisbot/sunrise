use super::*;

type EffectParts = Vec<Vec<Attached<dyn MobEffectPart>>>;

struct ResolvedEffects {
    ticks: EffectParts,
    added: EffectParts,
}

fn put_effect_parts(
    table: &mut EffectParts,
    key: crate::EffectKey,
    parts: Vec<Attached<dyn MobEffectPart>>,
) {
    let slot = key.0 as usize;
    if table.len() <= slot {
        table.resize(slot + 1, Vec::new());
    }
    table[slot] = parts;
}

// no wire: the load-owned table contains process-local trait objects.
// hidden: opaque resolution slot carried by the installation record.
/// Effect Parts subscribed to ticks or `on_effect_added`, frozen after effect keys and owners resolve.
#[doc(hidden)]
#[derive(Default)]
#[non_exhaustive]
pub struct ResolvedEffectTicks(OnceLock<ResolvedEffects>);

impl HookParts {
    pub(crate) fn effect_key(&self, key: crate::EffectKey) -> &[Attached<dyn MobEffectPart>] {
        installed()
            .and_then(|installed| installed.effect_ticks.0.get())
            .and_then(|resolved| resolved.added.get(key.0 as usize))
            .map_or(&[], Vec::as_slice)
    }
}

pub(crate) fn resolved_effects() -> &'static OnceLock<sunrise_mod_runtime::registry_keys::Effects> {
    static EMPTY: OnceLock<sunrise_mod_runtime::registry_keys::Effects> = OnceLock::new();
    installed().map_or(&EMPTY, |installed| &installed.effects)
}

/// Native declaration of a mob (status) effect.
///
/// Mirrors the content declaration `data/<ns>/sunrise/mob_effect/<path>.json`.
/// Behaviour attaches via `Registrar::mob_effect_part`. Instant effects are not
/// part of this definition (no engine field; content JSON has none either).
/// The icon is `assets/<ns>/textures/mob_effect/<path>.png` and the name is
/// `effect.<ns>.<path>`, as for content effects.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
#[derive(sunrise_mod_api_macros::Wire)]
pub struct MobEffectDefinition {
    /// Effect category: beneficial, harmful, or neutral.
    pub category: crate::EffectCategory,
    /// RGB color in `0x000000..=0xFFFFFF`.
    pub color: u32,
    /// Optional sort order among effects. `None` leaves the default.
    pub sort_order: Option<i32>,
    /// Attribute modifiers applied while the effect is active.
    pub attribute_modifiers: Vec<MobEffectAttributeModifier>,
}

impl MobEffectDefinition {
    /// A definition with `category` and `color`, no sort order, and no modifiers.
    pub fn new(category: crate::EffectCategory, color: u32) -> Self {
        Self {
            category,
            color,
            sort_order: None,
            attribute_modifiers: Vec::new(),
        }
    }

    /// Sets the sort order.
    pub fn with_sort_order(mut self, sort_order: i32) -> Self {
        self.sort_order = Some(sort_order);
        self
    }

    /// Appends an attribute modifier.
    pub fn with_attribute_modifier(mut self, modifier: MobEffectAttributeModifier) -> Self {
        self.attribute_modifiers.push(modifier);
        self
    }
}

/// One attribute modifier carried by a declared mob effect.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
#[derive(sunrise_mod_api_macros::Wire)]
pub struct MobEffectAttributeModifier {
    /// Attribute id as `namespace:path`.
    pub attribute: String,
    /// Modifier id as `namespace:path`.
    pub id: String,
    /// Amount at amplifier 0, scaled by `amplifier + 1`.
    pub amount: f64,
    /// How `amount` combines with the attribute's base value.
    pub operation: crate::AttributeOperation,
}

impl MobEffectAttributeModifier {
    /// A modifier for `attribute` with `id`, `amount`, and `operation`.
    pub fn new(
        attribute: impl Into<String>,
        id: impl Into<String>,
        amount: f64,
        operation: crate::AttributeOperation,
    ) -> Self {
        Self {
            attribute: attribute.into(),
            id: id.into(),
            amount,
            operation,
        }
    }
}

/// Engine-side record of a declared mob effect.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct MobEffectDeclaration {
    /// Declaring mod id.
    pub mod_id: &'static str,
    /// Qualified effect id (`namespace:path`).
    pub id: String,
    /// Declared definition.
    pub definition: MobEffectDefinition,
}

impl MobEffectDeclaration {
    /// The declaration of effect `id` by mod `mod_id`.
    pub fn new(mod_id: &'static str, id: String, definition: MobEffectDefinition) -> Self {
        Self {
            mod_id,
            id,
            definition,
        }
    }
}

/// Installed mob effect declarations, in registration order.
pub fn mob_effect_declarations() -> &'static [MobEffectDeclaration] {
    installed().map_or(&[], |installed| &installed.mob_effects)
}

/// Registrar operations for effects.
pub trait EffectsRegistrar {
    /// Request an effect by registry ID. A missing effect in the complete registry refuses load.
    fn effect_key(&mut self, id: &str) -> crate::EffectKey;
    /// Declare a mob effect: a bare `path` uses the calling mod's namespace, while an
    /// explicit `namespace:path` keeps that namespace.
    ///
    /// Registration is allowed only during [`Hooks::register`](crate::Hooks::register).
    /// Ids freeze before worlds open and join `minecraft:mob_effect` after vanilla.
    /// Those ids are network ids, so only `side = "both"` packages may declare,
    /// including a served namespace supplier.
    ///
    /// A duplicate (from any mod), a `minecraft:` id, an invalid id, a color above
    /// `0xFFFFFF`, or a malformed, duplicate-attribute, or non-finite modifier
    /// refuses with [`DeclarationError`](crate::DeclarationError) and refuses
    /// installation even if the returned error is ignored.
    ///
    /// Returns the [`EffectKey`](crate::EffectKey) that [`effect_key`](Self::effect_key)
    /// gives for the same id, for [`Registrar::mob_effect_part`](crate::Registrar::mob_effect_part).
    /// Declaring the same id also in content JSON refuses at content load. The
    /// translation key is `effect.<ns>.<path>`, like vanilla.
    fn declare_mob_effect(
        &mut self,
        path: &str,
        definition: MobEffectDefinition,
    ) -> Result<crate::EffectKey, crate::DeclarationError>;
    /// Attach first-insertion and tick behaviour to an effect declared by this package, by a content package it
    /// serves (`served_by`), or by an active dependency.
    /// An absent package with an active optional dependency row skips its Parts; other unknown
    /// effects refuse loading.
    fn attach_mob_effect_part(
        &mut self,
        effect: &crate::EffectKey,
        kind: &'static str,
        part: Arc<dyn MobEffectPart>,
    ) -> Result<(), MobEffectPartError>;
}

/// A refused effect Part registration.
///
/// This is a process-local registration error, not a `Wire` type.
///
/// ```compile_fail,E0277
/// fn requires_wire<T: mod_api::wire::Wire>() {}
/// requires_wire::<mod_api::MobEffectPartError>();
/// ```
// no wire: local mob-effect Part registration error.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MobEffectPartError {
    /// Vanilla effects keep vanilla behaviour.
    VanillaEffect {
        /// The vanilla effect that was requested.
        effect: crate::EffectKey,
    },
    /// This concrete Part type is already attached to the effect.
    Duplicate {
        /// The effect already carrying this Part type.
        effect: crate::EffectKey,
        /// The concrete Rust Part type name.
        part: String,
    },
    /// The effect key does not resolve to a requested registry slot.
    InvalidKey {
        /// The unresolved effect key.
        effect: crate::EffectKey,
    },
}

impl dyn crate::Registrar + '_ {
    /// Attach a Part to an effect declared by this package, by a content package it serves
    /// (`served_by`), or by an active dependency.
    /// The owning package's effect Parts (or, for a `served_by` content package, its serving
    /// native host's) run first. Other Parts execute in
    /// dispatch order, then registration order. Each Part keeps its own tick cadence.
    /// Vanilla effects refuse immediately.
    pub fn mob_effect_part<P: MobEffectPart>(
        &mut self,
        effect: &crate::EffectKey,
        part: P,
    ) -> Result<(), MobEffectPartError> {
        self.attach_mob_effect_part(effect, type_name::<P>(), Arc::new(part))
    }
}

/// Validate Part permissions against the actual effect owners and freeze Part dispatch order.
/// Call after effect-key completion, so unknown effects retain their ordinary refusal.
pub fn validate_effect_part_owners<'a>(
    owner: impl Fn(&str) -> Option<&'a str>,
    provider_admitted: impl Fn(&str) -> bool,
) -> Result<(), Vec<String>> {
    let Some(installed) = installed() else {
        return Ok(());
    };
    if installed.effect_ticks.0.get().is_some() {
        return Ok(());
    }
    let mut ids: Vec<_> = installed.keys.effects.keys().collect();
    ids.sort_unstable();
    let mut refused = Vec::new();
    let mut ticks = EffectParts::new();
    let mut added = EffectParts::new();
    for id in ids {
        let lost = |mod_id: &str| {
            optional_provider_lost(&installed.dependencies, &provider_admitted, mod_id, id)
        };
        let parts: Vec<_> = installed.keys.effects[id]
            .iter()
            .filter(|part| !lost(part.mod_id))
            .collect();
        if parts.is_empty() {
            continue;
        }
        let Some(owner) = owner(id) else {
            for part in parts {
                refused.push(format!("mod {} requested unknown effect {id}", part.mod_id));
            }
            continue;
        };
        for part in &parts {
            if !installed.dependencies.permits(part.mod_id, owner) {
                refused.push(format!("mod {} attached {} to effect {id}, declared by package {owner}; declare {owner} as a dependency", part.mod_id, part.type_name));
            }
        }
        if let Some(key) = crate::content::registry_keys::effect_key(id) {
            let mut tick_parts: Vec<_> = parts
                .iter()
                .filter(|part| {
                    part.part.effect_subscribed().iter().flatten().any(|hook| {
                        *hook as usize == HookId::ShouldApplyEffectTickThisTick as usize
                    })
                })
                .map(|part| (*part).clone())
                .collect();
            if !tick_parts.is_empty() {
                tick_parts.sort_by_key(|part| (part.mod_id != owner, part.mod_index, part.order));
                put_effect_parts(&mut ticks, key, tick_parts);
            }
            let mut added_parts: Vec<_> = parts
                .iter()
                .filter(|part| {
                    part.part
                        .effect_subscribed()
                        .iter()
                        .flatten()
                        .any(|hook| *hook as usize == HookId::OnEffectAdded as usize)
                })
                .map(|part| (*part).clone())
                .collect();
            if !added_parts.is_empty() {
                added_parts.sort_by_key(|part| (part.mod_id != owner, part.mod_index, part.order));
                put_effect_parts(&mut added, key, added_parts);
            }
        }
    }
    if refused.is_empty() {
        let _ = installed
            .effect_ticks
            .0
            .set(ResolvedEffects { ticks, added });
        Ok(())
    } else {
        Err(refused)
    }
}

/// Whether `mod_id` is an optional dependent of the package that owns the namespace of the
/// effect `id`, and that package was not admitted: its Part is dropped, not refused.
pub(crate) fn optional_provider_lost(
    dependencies: &crate::__private::EffectiveDependencies,
    provider_admitted: &dyn Fn(&str) -> bool,
    mod_id: &str,
    id: &str,
) -> bool {
    let namespace = id.split_once(':').map_or("", |(namespace, _)| namespace);
    mod_id != namespace
        && dependencies.kind(mod_id, namespace) == Some(crate::DependencyKind::Optional)
        && !provider_admitted(namespace)
}

/// Whether the resolved Parts attached to `key` subscribe to `hook`.
pub fn effect_key_listens(hook: HookId, key: crate::EffectKey) -> bool {
    if !has_part_hook(hook) {
        return false;
    }
    let Some(resolved) = installed().and_then(|installed| installed.effect_ticks.0.get()) else {
        return false;
    };
    match hook {
        HookId::ShouldApplyEffectTickThisTick => resolved
            .ticks
            .get(key.0 as usize)
            .is_some_and(|parts| !parts.is_empty()),
        HookId::ApplyEffectTick => resolved.ticks.get(key.0 as usize).is_some_and(|parts| {
            parts.iter().any(|part| {
                part.part
                    .effect_subscribed()
                    .iter()
                    .flatten()
                    .any(|subscribed| *subscribed as usize == HookId::ApplyEffectTick as usize)
            })
        }),
        HookId::OnEffectAdded => resolved
            .added
            .get(key.0 as usize)
            .is_some_and(|parts| !parts.is_empty()),
        _ => false,
    }
}

/// Run each effect Part's cadence and action in one pass with a journaled writable server host per Part.
pub fn dispatch_mob_effect_tick(
    host: &mut dyn crate::ServerHost,
    tick_count: i32,
    call: crate::__private::ApplyEffectTickCall<'_>,
) {
    let Some(resolved) = installed().and_then(|installed| installed.effect_ticks.0.get()) else {
        return;
    };
    let Some(attached) = resolved
        .ticks
        .get(call.effect.0 as usize)
        .filter(|parts| !parts.is_empty())
    else {
        return;
    };
    let crate::__private::ApplyEffectTickCall {
        effect,
        dimension,
        entity,
        amplifier,
        holder,
        health,
        max_health,
        food,
        active_effects,
        changes,
        keep,
    } = call;
    for (mod_id, part) in crate::entered_parts(
        HookId::ShouldApplyEffectTickThisTick,
        attached,
        "should_apply_effect_tick_this_tick",
    ) {
        let mut should = crate::ShouldApplyEffectTickThisTickEvent {
            effect,
            tick_count,
            amplifier,
            apply: false,
        };
        let apply = crate::runtime::invoke(
            HookId::ShouldApplyEffectTickThisTick,
            "should_apply_effect_tick_this_tick",
            mod_id,
            || {
                part.should_apply_effect_tick_this_tick(&*host, &mut should);
                should.apply
            },
        )
        .unwrap_or_default();
        if !apply {
            continue;
        }
        if crate::runtime::poisoned(HookId::ApplyEffectTick, mod_id) {
            continue;
        }
        let changes_len = changes.len();
        // Open the host transaction inside invoke so any unwind rolls back host writes before the panic fence.
        match crate::runtime::invoke(HookId::ApplyEffectTick, "apply_effect_tick", mod_id, || {
            match crate::HostTransaction::transaction(
                &mut *host,
                |host, _| -> Result<bool, core::convert::Infallible> {
                    let mut event = crate::ApplyEffectTickEvent {
                        effect,
                        dimension,
                        entity,
                        amplifier,
                        holder,
                        health,
                        max_health,
                        food,
                        active_effects,
                        changes: &mut *changes,
                        keep: *keep,
                    };
                    part.apply_effect_tick(host, &mut event);
                    Ok(event.keep)
                },
            ) {
                Ok(answered) => Some(answered),
                Err(crate::TransactionError::Aborted(never)) => match never {},
                Err(
                    error @ (crate::TransactionError::InvalidContext
                    | crate::TransactionError::Unavailable
                    | crate::TransactionError::CommitRefused),
                ) => {
                    log::warn!("mod {mod_id}: apply_effect_tick callback refused: {error:?}");
                    None
                }
            }
        }) {
            Some(Some(answered)) => {
                *keep = answered;
                if !*keep {
                    break;
                }
            }
            Some(None) | None => {
                changes.truncate(changes_len);
            }
        }
    }
}
