//! The client input fake: the input state a screen or input callback reads.
use crate::ClientModifiers;

// no wire: in-process testing harness state, not a mod boundary payload.
/// The input state a test's screen or input callback reads: where the pointer is, which
/// modifiers the window holds, and the game clock.
///
/// [`FakeHost`](super::FakeHost) answers `ClientHost::cursor`, `modifiers` and `millis` from
/// it; a read a test did not set answers the value before any input — the origin, no
/// modifier and zero milliseconds — so a test that does not care keeps working. Every other
/// client input read keeps its panic: the fake has no window, no key mapping and no
/// clipboard behind it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct FakeClientInput {
    cursor: [f32; 2],
    millis: u64,
    modifiers: ClientModifiers,
}

impl FakeClientInput {
    /// Put the pointer at `cursor`, in GUI pixels.
    pub fn set_cursor(&mut self, cursor: [f32; 2]) -> &mut Self {
        self.cursor = cursor;
        self
    }
    /// Set the game clock to `millis` milliseconds after the game's start, as the time a text
    /// field's cursor blinks by and a double click is told from two clicks.
    pub fn set_millis(&mut self, millis: u64) -> &mut Self {
        self.millis = millis;
        self
    }
    /// Hold `modifiers`, in GLFW's encoding, as the window reports them while a key is down.
    pub fn set_modifiers(&mut self, modifiers: ClientModifiers) -> &mut Self {
        self.modifiers = modifiers;
        self
    }
    pub(super) fn cursor(&self) -> [f32; 2] {
        self.cursor
    }
    pub(super) fn millis(&self) -> u64 {
        self.millis
    }
    pub(super) fn modifiers(&self) -> ClientModifiers {
        self.modifiers
    }
}
