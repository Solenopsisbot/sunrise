use super::*;

/// The bounds for general entity types, declared
/// once so the registrar, the codecs and the tests quote the same numbers.
/// The payload bound applies to mod-owned payload bytes only, never to a
/// record of a vanilla type. The quarantine bounds (with no vanilla
/// analogue) cap what the game preserves of a missing mod's records.
// exhaustive: the design's limits are one block; no further constants join it
pub mod limits {
    /// The most payload bytes one general entity record may carry. A payload
    /// one byte larger is refused, never truncated into a valid-looking
    /// entity.
    pub const PAYLOAD_LIMIT: usize = 65_536;
    /// The deepest nesting of a general entity's decoded data. The
    /// payload decode checks it.
    pub const MAX_NESTING: u32 = 32;
    /// The largest record a missing mod's quarantined general entity may
    /// occupy, as its encoded NBT size. A larger record is skipped with a
    /// warning rather than preserved. There is no vanilla analogue:
    /// vanilla deletes unknown-mod entities outright, and Sunrise's quarantine
    /// preserves records for missing mods.
    pub const QUARANTINE_RECORD_LIMIT: u64 = 69_632;
    /// The most quarantined general entity records one chunk may carry. The
    /// next one is skipped with a warning. There is no vanilla analogue:
    /// vanilla has no quarantine to bound.
    pub const QUARANTINE_CHUNK_LIMIT: usize = 256;
}

/// A general entity type's spawn category (supplied at
/// declaration; general types start as `MISC`, which never gains natural
/// spawning implicitly).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(sunrise_mod_api_macros::Wire)]
pub enum GeneralEntityCategory {
    /// Neither monster nor creature: no natural-spawn policy of its own.
    Misc,
}

/// Whether instances of a declared general type persist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(sunrise_mod_api_macros::Wire)]
pub enum GeneralSavePolicy {
    /// Instances save like ordinary entities do.
    Save,
    /// `noSave`: instances produce zero persisted records.
    NoSave,
}

/// A general entity type a mod declares, as the game reads it when it freezes
/// the type registry. The registry is data: no mod type adds an entry
/// to any hand-kept engine list.
#[derive(Clone, Debug)]
// exhaustive: only registration builds it; the game reads it
#[derive(sunrise_mod_api_macros::Wire)]
pub struct GeneralEntityTypeDeclaration {
    /// The declaring mod's id: the first key of the registry's sort order.
    pub mod_id: String,
    /// The type's namespaced id (`mymod:robot`).
    pub id: String,
    /// The type's spawn category.
    pub category: GeneralEntityCategory,
    /// The type's finite width in blocks, as supplied to the vanilla builder.
    pub width: f64,
    /// The type's finite height in blocks, as supplied to the vanilla builder.
    pub height: f64,
    /// Optional finite eye height above its feet in blocks
    /// (`EntityType.Builder.eyeHeight`). `None` uses
    /// `EntityDimensions.defaultEyeHeight`, `height * 0.85F`.
    pub eye_height: Option<f64>,
    /// Optional finite vehicle-local passenger point in blocks (`[x, y, z]`).
    /// `None` uses the top center of the box.
    pub passenger_attachment: Option<[f64; 3]>,
    /// Whether instances of the type persist.
    pub save_policy: GeneralSavePolicy,
    /// Whether the type may be summoned by name.
    pub summonable: bool,
    /// Whether the client can target the row for use and attack (`Entity.isPickable`).
    pub pickable: bool,
    /// The item `Entity.getPickResult` names for the type, if it names one: a
    /// namespaced item id (`mymod:balloon`) whose stack, with the item's own
    /// default components, a middle-click on the row puts in the player's
    /// hands. `None` keeps vanilla's `Entity.getPickResult` answer, no item.
    pub pick_item: Option<String>,
    /// Whether instances are immune to fire (`EntityType.Builder.fireImmune`), which
    /// `Entity.fireImmune` answers and `Entity.isOnFire` honours.
    pub fire_immune: bool,
    /// How instances respond to a piston. The vanilla default is `PushPull`.
    pub piston_push_reaction: crate::PushReaction,
    /// Tracking distance in chunks, stored directly like vanilla's signed integer.
    /// Zero keeps instances in server simulation without pairing them to clients.
    pub tracking_chunks: i32,
    /// Update interval in ticks, stored directly like vanilla's signed integer.
    /// `i32::MAX` is vanilla's no-update-interval value.
    pub update_interval: i32,
    /// The payload schema version instances of the type carry.
    pub payload_version: u16,
    /// The Minecraft feature flags this type requires (`EntityType.Builder.requiredFeatures`),
    /// every one of which must be enabled in a world (`EntityType.isEnabled`) for the type to
    /// spawn or load there.
    pub required_features: Vec<crate::FeatureFlag>,
}

/// The eye height the engine reads for a declaration: the one it declared, or
/// vanilla's `EntityDimensions.defaultEyeHeight` (`height * 0.85F`).
impl GeneralEntityTypeDeclaration {
    /// `EntityDimensions.eyeHeight()` of the type, in blocks above its feet: the
    /// declared eye height, else `height * 0.85F`. Vanilla keeps the eye height
    /// as a `float`, so both routes end in `f32` and a declaration that names
    /// none reads exactly what it read before the field existed.
    pub fn resolved_eye_height(&self) -> f32 {
        self.eye_height
            .map_or(self.height as f32 * 0.85_f32, |eye| eye as f32)
    }
}

/// A placeholder to build a declaration from: empty ids, a miscellaneous type that saves, vanilla's
/// default player-sized box, no pick item and no requirements. Registration validates what a mod sets.
impl Default for GeneralEntityTypeDeclaration {
    fn default() -> Self {
        Self {
            mod_id: String::new(),
            id: String::new(),
            category: GeneralEntityCategory::Misc,
            width: 0.6,
            height: 1.8,
            eye_height: None,
            passenger_attachment: None,
            save_policy: GeneralSavePolicy::Save,
            summonable: true,
            pickable: false,
            pick_item: None,
            fire_immune: false,
            piston_push_reaction: crate::PushReaction::PushPull,
            tracking_chunks: 5,
            update_interval: 3,
            payload_version: 1,
            required_features: Vec::new(),
        }
    }
}

/// Why a mod's general entity type declaration was refused
/// ([`Registrar::declare_general_entity`](GeneralTypesRegistrar::declare_general_entity)).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(sunrise_mod_api_macros::Wire)]
pub enum GeneralEntityRegistrationError {
    /// The registry is frozen: declarations are only accepted while the game
    /// is still in its registration phase, before any world or connection
    /// opens.
    Frozen,
    /// Only both-side packages (and both-side served namespace suppliers) may declare entity
    /// types, which the network names.
    WrongSide,
    /// The type's id is malformed, empty, or too long for the pairing payload (32767 UTF-16
    /// units) or for a saved NBT string (65535 bytes of modified UTF-8).
    InvalidId,
    /// Another declaration or built-in entity type already covers the key.
    Duplicate,
    /// A dimension, eye height or passenger attachment component is NaN or infinite.
    NotFinite,
    /// The pick item is not a `namespace:path` identifier. Whether the item is
    /// registered is the item registry's business: another mod may declare it.
    InvalidPickItem,
}

/// The general entity types mods declared.
pub fn general_entity_type_declarations() -> &'static [GeneralEntityTypeDeclaration] {
    installed().map_or(&[], |installed| &installed.general_entity_types)
}

/// Registration of general entity types: one frozen registry of
/// namespaced types, filled before worlds or connections open.
pub trait GeneralTypesRegistrar {
    /// Declare a general entity type (vanilla's
    /// `EntityType` builder, NeoForge's `RegisterEvent`): a bare `path` uses
    /// this mod's namespace (`robot` of `mymod` is `mymod:robot`), while an
    /// explicit valid `namespace:path` keeps its namespace. Supply its category, its
    /// finite `width` and `height` in blocks, its eye height, its passenger
    /// attachment, its save and summon policy, whether it is pickable, the item
    /// a middle-click picks, whether it is fire immune
    /// (`EntityType.Builder.fireImmune`), its signed integer tracking distance and
    /// update interval, its payload schema version and the Minecraft feature flags
    /// (`FeatureFlag`) it requires (`EntityType.Builder.requiredFeatures`).
    /// A `tracking_chunks` value of zero keeps instances in server simulation
    /// without pairing them to clients.
    ///
    /// Returns the type's registered [`EntityTypeKey`](crate::EntityTypeKey), the same key
    /// `r.entity_type_key` resolves for that id.
    ///
    /// Pass `false` for vanilla's plain `Entity.isPickable` default. Pass `true`
    /// to let the player's crosshair target the declared box for use and attack.
    /// This does not make the box solid.
    /// Pass `false` for `fire_immune` unless the type should never burn (vanilla's builder
    /// default). Instances of an immune type read `fire_immune` as `true` and are never on fire.
    /// `piston_push_reaction` defaults to vanilla's `PushPull` when omitted (`None`).
    ///
    /// `eye_height` is the type's finite eye height above its feet in blocks
    /// (`EntityType.Builder.eyeHeight`): what `Entity.getEyeY` reads, what a rider's
    /// gaze and the fluids at the eye use. `None` keeps vanilla's
    /// `EntityDimensions.defaultEyeHeight`, `height * 0.85F`, exactly.
    ///
    /// `pick_item` is `Entity.getPickResult` for the type: the namespaced item a
    /// middle-click on the row puts in a creative player's hand, built as a
    /// one-item stack with the item's own default components. `None` picks
    /// nothing, as a plain `Entity` does. A type whose pick depends on its own
    /// state cannot name a fixed item: the row's payload holds the state, and the
    /// type's tick answers with the item its state calls for.
    ///
    /// `passenger_attachment` is the finite `[x, y, z]` passenger point in vehicle-local
    /// blocks, rotated with the vehicle's yaw. `None` uses `[0.0, height, 0.0]`.
    ///
    /// Every flag in `required_features` must be enabled in a world (`EntityType.isEnabled`)
    /// for instances of the type to spawn or load there. Mod dependencies belong in
    /// `sunrise-mod.toml`, not `required_features`.
    ///
    /// Registration is attributed to the caller. The declaring mod and any package
    /// serving the namespace through that mod must be `side = "both"`.
    ///
    /// A malformed ID, a duplicate of any registered entity type (including vanilla),
    /// a non-finite dimension, eye height or attachment, a pick item that is not a
    /// `namespace:path` identifier, or a declaration after the registry froze
    /// refuses, naming the mod, without panicking. Invalid input is refused, never clamped.
    fn declare_general_entity(
        &mut self,
        path: &str,
        category: GeneralEntityCategory,
        width: f64,
        height: f64,
        eye_height: Option<f64>,
        passenger_attachment: Option<[f64; 3]>,
        save_policy: GeneralSavePolicy,
        summonable: bool,
        pickable: bool,
        pick_item: Option<&str>,
        fire_immune: bool,
        piston_push_reaction: Option<crate::PushReaction>,
        tracking_chunks: i32,
        update_interval: i32,
        payload_version: u16,
        required_features: &[crate::FeatureFlag],
    ) -> Result<crate::EntityTypeKey, GeneralEntityRegistrationError>;
}

#[cfg(test)]
mod eye_height_tests {
    use super::*;

    /// A declaration that names no eye height reads vanilla's
    /// `EntityDimensions.defaultEyeHeight`, `height * 0.85F` in `float`;
    /// one that names one reads it, narrowed to the `float` vanilla keeps.
    #[test]
    fn the_eye_height_is_the_declared_one_or_vanillas_fraction() {
        let player = GeneralEntityTypeDeclaration {
            width: 0.6,
            height: 1.8,
            ..GeneralEntityTypeDeclaration::default()
        };
        assert_eq!(player.resolved_eye_height(), 1.8_f32 * 0.85_f32);
        let balloon = GeneralEntityTypeDeclaration {
            height: 2.4,
            eye_height: Some(0.6),
            ..GeneralEntityTypeDeclaration::default()
        };
        assert_eq!(balloon.resolved_eye_height(), 0.6_f32);
        // The fraction follows the declared height, not the default box.
        let tall = GeneralEntityTypeDeclaration {
            height: 2.4,
            ..GeneralEntityTypeDeclaration::default()
        };
        assert_eq!(tall.resolved_eye_height(), 2.4_f32 * 0.85_f32);
    }
}
