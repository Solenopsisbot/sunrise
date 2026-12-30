//! Native declaration of sound events (`minecraft:sound_event`).
use super::*;

/// Vanilla `SoundEvent` range: a variable event uses `16 * max(volume, 1)`,
/// a fixed event uses the stored distance (`SoundEvent.getRange`).
///
/// The range decides which players the server sends a level sound to. The
/// client attenuates every event by its `sounds.json` distance, and
/// `/playsound` always uses the variable formula, as vanilla does.
#[derive(Clone, Copy, Debug, PartialEq)]
// no wire: local sound-event range; only the server reads it.
// exhaustive: Variable and Fixed cover vanilla's two constructors
pub enum SoundEventRange {
    /// `SoundEvent.createVariableRangeEvent`: range follows volume.
    Variable,
    /// `SoundEvent.createFixedRangeEvent`: a finite distance greater than zero.
    Fixed(f32),
}

impl SoundEventRange {
    /// Whether a fixed range is finite and greater than zero. Variable always is.
    pub fn is_valid(self) -> bool {
        match self {
            Self::Variable => true,
            Self::Fixed(range) => range.is_finite() && range > 0.0,
        }
    }

    /// `SoundEvent.getRange(volume)`: Fixed ignores volume; Variable is
    /// `16 * max(volume, 1)`.
    pub fn range(self, volume: f32) -> f32 {
        match self {
            Self::Variable => 16.0 * volume.max(1.0),
            Self::Fixed(range) => range,
        }
    }
}

/// A declared sound event, stable for the process lifetime and safe to store
/// in mod state. Other hooks take [`Self::key`] where they already accept a
/// [`SoundEventKey`](crate::SoundEventKey).
///
/// Declaration appends the id to the `minecraft:sound_event` protocol
/// registry after every vanilla entry, in registration order, identically on
/// the server and on a client running the same mods. Sound packets then carry
/// the registered numeric id. A client without the declaring mod is refused
/// by the content identity check. `sounds.json` still supplies the sound
/// files and subtitle; a missing `assets/<namespace>/sounds.json` entry still
/// plays nothing. There is no unregister.
#[derive(Clone, Debug, PartialEq)]
// no wire: process-local handle; packets carry the registered numeric id.
// exhaustive: only registration builds a handle
pub struct SoundEventHandle {
    key: crate::SoundEventKey,
    category: crate::SoundSource,
    range: SoundEventRange,
}

impl SoundEventHandle {
    fn new(
        key: crate::SoundEventKey,
        category: crate::SoundSource,
        range: SoundEventRange,
    ) -> Self {
        Self {
            key,
            category,
            range,
        }
    }

    /// The validated event name other sound consumers already accept.
    pub fn key(&self) -> crate::SoundEventKey {
        self.key.clone()
    }

    /// The fully qualified event name (`namespace:path`).
    pub fn id(&self) -> &str {
        self.key.as_str()
    }

    /// The mixer group declared with the event.
    ///
    /// Play calls that already pass a [`SoundSource`](crate::SoundSource)
    /// keep that caller-chosen source, as vanilla does. The declared group
    /// is the event's own mixer category for consumers that read the handle.
    pub fn category(&self) -> crate::SoundSource {
        self.category
    }

    /// The declared variable or fixed range.
    pub fn range(&self) -> SoundEventRange {
        self.range
    }
}

/// Engine-side record of a declared sound event.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
// no wire: engine-side declaration record
pub struct SoundEventDeclaration {
    /// Declaring mod id.
    pub mod_id: &'static str,
    /// Qualified event id (`namespace:path`).
    pub id: String,
    /// Declared mixer group.
    pub category: crate::SoundSource,
    /// Declared range.
    pub range: SoundEventRange,
}

impl SoundEventDeclaration {
    /// The record of event `id`, declared by `mod_id`.
    pub fn new(
        mod_id: &'static str,
        id: String,
        category: crate::SoundSource,
        range: SoundEventRange,
    ) -> Self {
        Self {
            mod_id,
            id,
            category,
            range,
        }
    }
}

/// Installed sound event declarations, in registration order.
// hidden: engine registry installation; mods declare events through Registrar.
#[doc(hidden)]
pub fn sound_event_declarations() -> &'static [SoundEventDeclaration] {
    installed().map_or(&[], |installed| &installed.sound_events)
}

/// Look up a declared sound event by qualified id after installation.
// hidden: engine read-back of a declaration recorded at load.
#[doc(hidden)]
pub fn sound_event_declaration(id: &str) -> Option<&'static SoundEventDeclaration> {
    sound_event_declarations()
        .iter()
        .find(|declaration| declaration.id == id)
}

/// Server hearing range of a named sound event at `volume`.
///
/// A declared event uses [`SoundEventRange::range`]. An undeclared event
/// uses the vanilla variable formula.
// hidden: server broadcast hearing range.
#[doc(hidden)]
pub fn sound_event_hearing_range(id: &str, volume: f32) -> f32 {
    sound_event_declaration(id)
        .map(|declaration| declaration.range)
        .unwrap_or(SoundEventRange::Variable)
        .range(volume)
}

/// Declared fixed hearing range of `id`, if the event was declared Fixed.
// hidden: send paths that keep their own vanilla volume formula otherwise.
#[doc(hidden)]
pub fn declared_fixed_sound_range(id: &str) -> Option<f32> {
    match sound_event_declaration(id).map(|declaration| declaration.range) {
        Some(SoundEventRange::Fixed(range)) => Some(range),
        Some(SoundEventRange::Variable) | None => None,
    }
}

/// Build a handle for a declaration the registrar already validated.
// hidden: the registrar constructs handles; mods receive them from declare_sound_event.
#[doc(hidden)]
pub fn sound_event_handle(
    key: crate::SoundEventKey,
    category: crate::SoundSource,
    range: SoundEventRange,
) -> SoundEventHandle {
    SoundEventHandle::new(key, category, range)
}

/// Registration of sound events ([`Registrar::declare_sound_event`](SoundEventsRegistrar::declare_sound_event)).
pub trait SoundEventsRegistrar {
    /// Declare a sound event: a bare `path` uses the calling mod's namespace,
    /// while an explicit `namespace:path` keeps that namespace.
    ///
    /// Registration is allowed only during [`Hooks::register`](crate::Hooks::register).
    /// Ids freeze before worlds open. Only `side = "both"` packages may declare,
    /// including a served namespace supplier, because a joining client must
    /// have the same events.
    ///
    /// A malformed id, a `minecraft` namespace id, a duplicate (from any mod;
    /// the first declaration stands), a built-in `minecraft:sound_event` entry,
    /// or a fixed range that is not finite and greater than zero refuses with
    /// [`DeclarationError`](crate::DeclarationError) and refuses installation
    /// even if the returned error is ignored. The refusal names the mod, the
    /// id, and the reason. A duplicate names both declaring mods.
    ///
    /// Returns a [`SoundEventHandle`] whose [`SoundEventHandle::key`] is the
    /// [`SoundEventKey`](crate::SoundEventKey) existing consumers accept, for
    /// example a [`BlockSoundType`](crate::BlockSoundType) slot. The handle is
    /// stable for the process lifetime.
    ///
    /// The id is appended to the `minecraft:sound_event` protocol registry
    /// after every vanilla entry, in registration order. The server and a
    /// client running the same mods share that order, so sound packets carry
    /// the registered numeric id. A client without the declaring mod is
    /// refused at join by the content identity check. A vanilla client cannot
    /// join a server whose mods declare sound events.
    ///
    /// [`SoundEventRange::Fixed`] is the hearing range of sounds the server
    /// plays through the event, regardless of volume. `/playsound` ignores it
    /// and uses the variable formula, and the client attenuates by the
    /// `sounds.json` distance, as vanilla does. Provide the event in
    /// `assets/<namespace>/sounds.json` if the client should play it.
    /// `sounds.json` resolution itself is unchanged. There is no unregister.
    ///
    /// The declared [`SoundSource`](crate::SoundSource) is the event's mixer
    /// group on the handle. Play calls that already pass a source keep that
    /// caller-chosen source.
    fn declare_sound_event(
        &mut self,
        id: &str,
        category: crate::SoundSource,
        range: SoundEventRange,
    ) -> Result<SoundEventHandle, crate::DeclarationError>;
}

#[cfg(test)]
mod tests {
    use super::SoundEventRange;

    #[test]
    fn sound_event_range_fixed_ignores_volume_and_variable_follows_vanilla() {
        assert_eq!(SoundEventRange::Fixed(8.0).range(0.25), 8.0);
        assert_eq!(SoundEventRange::Fixed(8.0).range(1.0), 8.0);
        assert_eq!(SoundEventRange::Fixed(8.0).range(4.0), 8.0);
        assert_eq!(SoundEventRange::Variable.range(0.25), 16.0);
        assert_eq!(SoundEventRange::Variable.range(1.0), 16.0);
        assert_eq!(SoundEventRange::Variable.range(2.5), 40.0);
        assert_eq!(SoundEventRange::Variable.range(0.5), 16.0 * 0.5f32.max(1.0));
        assert_eq!(SoundEventRange::Variable.range(3.0), 16.0 * 3.0f32.max(1.0));
    }
}
