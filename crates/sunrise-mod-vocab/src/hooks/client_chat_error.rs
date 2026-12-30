//! The `client_chat_error` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A player message failed validation and the chat shows vanilla's red italic
    /// `chat.validation_error` line: an unknown sender's message, a failed
    /// signature or chain check, or a message the
    /// client could not validate. It fires once the line is shown, after Chat Delay lets
    /// it through, at the same moment `client_chat_received` uses for other lines;
    /// vanilla's error path is separate and has no NeoForge event, so this hook has no
    /// NeoForge name. `client_chat_received` keeps NeoForge's
    /// `ClientChatReceivedEvent` contract for messages that pass validation;
    /// validation errors are told here instead, and a listener to both hears one or the
    /// other, never both.
    /// `sender` is the player's UUID (vanilla's `UUID` argument), including a sender
    /// that is not in the player list. `chat_type` is the bound chat type's registry
    /// name (`minecraft:chat_type`; `None` for an id the synced registry does not
    /// hold). `message` is the decorated error line as the chat shows
    /// it. Observe only: the hook cannot cancel or replace the line. Not fired when the
    /// line is not shown (social interactions hide the player, the Chat option hides
    /// player chat, or no logical player is in the world). Client-side.
    #[hook(
        receiver = "read",
        dispatch = "api_carrier",
        side = "client",
        contract = "listen",
        cancellable = false
    )]
    fn client_chat_error(sender: u128, chat_type: Option<&str>, message: &Text);
}
