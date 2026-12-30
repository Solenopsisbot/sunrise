/// The hook points. Each does nothing in Sunrise.
#[cfg(feature = "client")]
impl crate::game::ClientGame<'_> {
    /// A validation error's decorated line showed in the chat, at the moment
    /// `client_chat_received` uses for other lines.
    pub(in crate::game) fn native_client_chat_error(
        &self,
        lp: &crate::game::ClientTurn,
        call: mod_api::__private::ClientChatErrorCall<'_>,
    ) {
        self.fire_client_chat_error(lp, call);
    }
}
