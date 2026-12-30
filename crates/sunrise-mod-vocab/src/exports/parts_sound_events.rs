//! Exports of `crate::parts` items defined in `parts/sound_events.rs`.
pub use parts::{SoundEventHandle, SoundEventRange};
mod __private {
    pub use crate::parts::{
        SoundEventDeclaration, declared_fixed_sound_range, sound_event_declaration,
        sound_event_declarations, sound_event_handle, sound_event_hearing_range,
    };
}
