use super::*;

/// The vanilla class a declared living type is built on, without copying a
/// vanilla mob: it decides which living pipeline the type gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(sunrise_mod_api_macros::Wire)]
pub enum LivingEntityBase {
    /// `PathfinderMob`: a living `Mob` whose navigation is ground pathfinding,
    /// with no vanilla goals, sounds or saved class fields of its own. Its
    /// behaviour is the mod's, through its [`EntityPart`](crate::EntityPart)
    /// goals and hooks.
    PathfinderMob,
}

/// What a mod declares about a living entity type
/// ([`Registrar::declare_living_entity`](LivingEntityTypesRegistrar::declare_living_entity)):
/// the type's base, spawn category, box, default attributes and tracking. Omitted
/// attributes take the bare `Mob`'s own defaults
/// (`Mob.createMobAttributes`), never a vanilla mob's.
#[derive(Clone, Debug, PartialEq)]
// exhaustive: only registration builds it; the game reads it
#[derive(sunrise_mod_api_macros::Wire)]
pub struct LivingEntityType {
    /// The class the type is built on.
    pub base: LivingEntityBase,
    /// The type's spawn category (`crate::MobCategory`).
    pub category: crate::MobCategory,
    /// The type's finite width in blocks.
    pub width: f64,
    /// The type's finite height in blocks.
    pub height: f64,
    /// The type's finite eye height in blocks, `height * 0.85` by default.
    pub eye_height: f64,
    /// Default attribute bases that differ from the bare `Mob`'s, by attribute
    /// id (`minecraft:max_health`). Every attribute is part of the type's
    /// supplier, so a mob of the type spawns with it.
    pub attributes: Vec<(String, f64)>,
    /// Whether the type never burns (`EntityType.Builder.fireImmune`).
    pub fire_immune: bool,
    /// Whether instances may exist in Peaceful.
    pub allowed_in_peaceful: bool,
    /// Tracking distance in chunks, stored like vanilla's signed integer. Zero
    /// keeps instances in server simulation without pairing them to clients.
    pub tracking_chunks: i32,
    /// Update interval in ticks, stored like vanilla's signed integer.
    pub update_interval: i32,
}

/// A `PathfinderMob`-based living type with no attributes of its own beyond the
/// bare `Mob`'s, in the `creature` category, with vanilla's default tracking.
impl Default for LivingEntityType {
    fn default() -> Self {
        Self {
            base: LivingEntityBase::PathfinderMob,
            category: crate::MobCategory::Creature,
            width: 0.6,
            height: 1.8,
            // `EntityDimensions.defaultEyeHeight` is `height * 0.85`.
            eye_height: 1.8 * 0.85,
            attributes: Vec::new(),
            fire_immune: false,
            allowed_in_peaceful: true,
            tracking_chunks: 5,
            update_interval: 3,
        }
    }
}

/// A living entity type a mod declared, as the game reads it when it builds the
/// type's row.
#[derive(Clone, Debug, PartialEq)]
// exhaustive: only registration builds it; the game reads it
#[derive(sunrise_mod_api_macros::Wire)]
pub struct LivingEntityTypeDeclaration {
    /// The declaring mod's id.
    pub mod_id: String,
    /// The type's namespaced id (`mymod:robot`).
    pub id: String,
    /// What the mod declared about it.
    pub declaration: LivingEntityType,
}

/// Why a mod's living entity type declaration was refused
/// ([`Registrar::declare_living_entity`](LivingEntityTypesRegistrar::declare_living_entity)).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(sunrise_mod_api_macros::Wire)]
pub enum LivingEntityRegistrationError {
    /// The registry is frozen: declarations are only accepted while the game
    /// is still in its registration phase, before any world or connection
    /// opens.
    Frozen,
    /// Only both-side packages (and both-side served namespace suppliers) may declare entity
    /// types, which the network names.
    WrongSide,
    /// The type's id is malformed, empty, or too long for the pairing payload or a saved NBT
    /// string.
    InvalidId,
    /// Another declaration or built-in entity type already covers the key.
    Duplicate,
    /// A dimension, eye height or attribute base is NaN or infinite.
    NotFinite,
    /// An attribute id is not a `namespace:path` identifier, or the same
    /// attribute appears twice.
    InvalidAttribute,
}

/// The living entity types mods declared.
pub fn living_entity_type_declarations() -> &'static [LivingEntityTypeDeclaration] {
    installed().map_or(&[], |installed| &installed.living_entity_types)
}

/// Registration of living entity types: one frozen registry of namespaced
/// types, filled before worlds or connections open.
pub trait LivingEntityTypesRegistrar {
    /// Declare a living entity type in code (vanilla's
    /// `EntityType.Builder.of(PathfinderMob::new, MobCategory.CREATURE)`,
    /// NeoForge's `RegisterEvent` and `EntityAttributeCreationEvent`): a bare
    /// `path` uses this mod's namespace (`robot` of `mymod` is `mymod:robot`),
    /// while an explicit valid `namespace:path` keeps its namespace.
    ///
    /// The type takes the base's living pipeline — health, attributes,
    /// equipment, hurt and death, living physics, the mob tick and goals — and
    /// nothing a vanilla mob has: no vanilla goals, sounds, model or saved
    /// class fields. Its behaviour comes from the [`EntityPart`](crate::EntityPart)
    /// attached to it (`Registrar::entity_part`): `register_goals` puts its
    /// goals in the mob's selectors beside the vanilla goals it is also given,
    /// and its other hooks run for it as they do for any mob.
    ///
    /// `description.attributes` are attribute bases on top of the bare `Mob`'s
    /// own set (`Mob.createMobAttributes`: the attributes common to the loaded
    /// vanilla living suppliers at their registered defaults, plus follow range
    /// at its registered default); an attribute omitted keeps that base. An
    /// attribute the game does not know refuses the resource load, naming the
    /// type.
    ///
    /// Returns the type's registered [`EntityTypeKey`](crate::EntityTypeKey), the same key
    /// `r.entity_type_key` resolves for that id.
    ///
    /// Registration is attributed to the caller. The declaring mod and any package
    /// serving the namespace through that mod must be `side = "both"`.
    ///
    /// A malformed ID, a duplicate of any registered entity type (including vanilla),
    /// a non-finite dimension, eye height or attribute base, a malformed or repeated
    /// attribute id, or a declaration after the registry froze refuses, naming the
    /// mod, without panicking. Invalid input is refused, never clamped.
    fn declare_living_entity(
        &mut self,
        path: &str,
        description: LivingEntityType,
    ) -> Result<crate::EntityTypeKey, LivingEntityRegistrationError>;
}
