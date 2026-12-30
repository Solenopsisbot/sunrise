#[test]
fn a_validation_error_reaches_every_listener_with_its_fields() {
    struct Listener(&'static str);
    #[mod_api::__subscriptions]
    impl Hooks for Listener {
        fn client_chat_error(&self, _: &dyn ClientHost, event: &mut ClientChatErrorEvent<'_>) {
            assert_eq!(event.sender, 0x1234);
            assert_eq!(event.chat_type, Some("minecraft:chat"));
            assert!(*event.message == Text);
            LOG.with(|log| log.borrow_mut().push(self.0));
        }
    }
    thread_local! {
        static LOG: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let mods: Vec<ModEntry> = vec![
        ModEntry::new("first", Box::new(Listener("first"))),
        ModEntry::new("second", Box::new(Listener("second"))),
    ];
    install(mods.into());
    dispatch_client_chat_error(
        &TestHost,
        calls::ClientChatErrorCall {
            sender: 0x1234,
            chat_type: Some("minecraft:chat"),
            message: &Text,
        },
    );
    assert_eq!(LOG.with(|log| log.take()), ["first", "second"]);
}
