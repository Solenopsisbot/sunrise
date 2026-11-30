//! The `customize_chat_overlay` hooks and helpers: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The in-game chat is about to be drawn (NeoForge's `CustomizeGuiOverlayEvent.Chat`, in
    /// `Gui.renderChat`): `gui_width` and `gui_height` are the scaled GUI size in GUI pixels,
    /// `partial_tick` the frame's partial tick, and `x` and `y` come in as the chat's
    /// bottom-left corner in GUI pixels (0 and the GUI height minus 40, vanilla's place); move
    /// them to draw the chat elsewhere. `focused` is whether the chat screen is open, and
    /// `draw` paints under the chat, before its lines, so a mod that moves it can draw its own
    /// replacement in place. Asked once a frame the chat layer draws, focused or not; not while
    /// the chat is hidden (F1 with the chat closed). Only the drawing moves: the chat screen's
    /// input box, and clicks and hovers on messages, stay where vanilla puts them, as with
    /// NeoForge. Client-side.
    #[hook(
        receiver = "read",
        dispatch = "flat",
        side = "client",
        version = 2,
        contract = "listen",
        neoforge = "CustomizeGuiOverlayEvent.Chat",
        cancellable = false
    )]
    fn customize_chat_overlay(
        gui_width: i32,
        gui_height: i32,
        partial_tick: f32,
        focused: bool,
        x: &mut i32,
        y: &mut i32,
        draw: &mut dyn DrawContext,
    );
}
