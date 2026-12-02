//! `FakeHost`'s payload sends: the token check, one player's send, a bundle, the group sends, and
//! what an aborted transaction keeps.
use crate::prelude::{PayloadsBackendMut, PayloadsServerHost, PlayersHost};
use crate::testing::FakeHost;
use crate::{
    HostTransaction, IPayloadContext, ModEntry, PayloadAccepted, PayloadBundle, PayloadBytes,
    PayloadId, PayloadSendError, PlayerRef, ToClient, Wire,
};
use std::cell::RefCell;

#[derive(Debug, PartialEq, Wire)]
struct Counter {
    counter: u8,
}

fn ignore<T>(_: T, _: &mut dyn IPayloadContext) -> Result<(), String> {
    Ok(())
}

thread_local! {
    /// The two clientbound tokens the load's registrar handed out, kept for the sends.
    static FIRST: RefCell<Option<ToClient<Counter>>> = const { RefCell::new(None) };
    static SECOND: RefCell<Option<ToClient<Counter>>> = const { RefCell::new(None) };
}

struct Channels;
#[mod_api::__subscriptions]
impl crate::Hooks for Channels {
    fn register(&self, r: &mut dyn crate::Registrar, _: &crate::RegistrationContext) {
        let mut payloads = r.payload_handlers();
        let mut view = payloads.registrar("1");
        let first = view.play_to_client_typed(PayloadId("test:first".into()), ignore::<Counter>);
        let second = view.play_to_client_typed(PayloadId("test:second".into()), ignore::<Counter>);
        FIRST.set(Some(first));
        SECOND.set(Some(second));
    }
}

/// Install this test thread's load with the two channels, returning the tokens it handed out.
fn install() -> (ToClient<Counter>, ToClient<Counter>) {
    crate::parts::tests::install_parts_fixture(&[ModEntry::new("test", Box::new(Channels))])
        .unwrap();
    let take = |channel: &'static std::thread::LocalKey<RefCell<Option<ToClient<Counter>>>>| {
        channel.with(|token| token.borrow_mut().take().unwrap())
    };
    (take(&FIRST), take(&SECOND))
}

fn online() -> (FakeHost, PlayerRef, PlayerRef) {
    let mut host = FakeHost::new();
    host.join(1, 10);
    host.join(2, 20);
    let first = host.player(1).unwrap();
    let second = host.player(2).unwrap();
    (host, first, second)
}

fn entry(player: PlayerRef, id: &str, bytes: Vec<u8>) -> (PlayerRef, PayloadId, Vec<u8>) {
    (player, PayloadId(id.into()), bytes)
}

/// The recorder's entries as plain values, since `FakePayload` is non-exhaustive to this crate.
fn recorded(host: &FakeHost) -> Vec<(PlayerRef, PayloadId, Vec<u8>)> {
    host.payloads
        .iter()
        .map(|sent| (sent.player, sent.id.clone(), sent.bytes.clone()))
        .collect()
}

/// A claim the load never handed out: the same declaration, another load.
fn stale(token: &ToClient<Counter>) -> ToClient<Counter> {
    let mut claim = token.token().clone();
    claim.load += 1;
    let mut bytes = crate::wire::Writer::new();
    crate::wire::Wire::put(&claim, &mut bytes);
    crate::wire::Reader::decode(&bytes.into_bytes()).unwrap()
}

#[test]
fn a_typed_send_records_the_channel_and_the_encoded_body_for_its_player() {
    let (first_channel, _) = install();
    let (mut host, first, _) = online();
    assert_eq!(
        first_channel.send(&mut host, first, &Counter { counter: 7 }),
        Ok(PayloadAccepted::Queued)
    );
    assert_eq!(
        recorded(&host),
        [entry(first, "test:first", vec![7])],
        "one byte for one u8 field"
    );
}

#[test]
fn the_recorded_body_decodes_with_the_token_s_value_type() {
    let (first_channel, _) = install();
    let (mut host, first, _) = online();
    let sent = Counter { counter: 42 };
    first_channel.send(&mut host, first, &sent).unwrap();
    let body = &host.payloads[0].bytes;
    assert_eq!(
        crate::wire::Reader::decode::<Counter>(body).unwrap(),
        sent,
        "the reader accepts the fake's body as the client's handler would"
    );
}

#[test]
fn a_send_to_a_player_who_changed_handle_is_refused_and_records_nothing() {
    install();
    let (mut host, first, _) = online();
    // They rejoined as another entity: the old handle no longer names them.
    host.players.get_mut(1).unwrap().entity = 11;
    assert_eq!(
        PayloadsBackendMut::player_send_payload(
            &mut host,
            first,
            &PayloadId("test:first".into()),
            PayloadBytes(vec![1])
        ),
        Err(PayloadSendError::StaleEpoch)
    );
    assert!(host.payloads.is_empty());
}

#[test]
fn send_to_all_records_one_entry_per_online_player() {
    let (first_channel, _) = install();
    let (mut host, first, second) = online();
    assert_eq!(
        first_channel.send_to_all(&mut host, &Counter { counter: 5 }),
        Ok(2)
    );
    let recipients: Vec<PlayerRef> = host.payloads.iter().map(|sent| sent.player).collect();
    assert_eq!(recipients, [first, second]);
    assert!(host.payloads.iter().all(|sent| sent.bytes == [5]));
}

#[test]
fn a_group_send_skips_a_stale_player_and_counts_only_the_accepted() {
    install();
    let (mut host, first, second) = online();
    host.players.get_mut(1).unwrap().entity = 11;
    assert_eq!(
        host.players_send_payload(
            &[first, second],
            &PayloadId("test:first".into()),
            PayloadBytes(vec![3])
        ),
        1
    );
    assert_eq!(recorded(&host), [entry(second, "test:first", vec![3])]);
}

#[test]
fn a_bundle_records_its_entries_in_bundle_order() {
    let (first_channel, second_channel) = install();
    let (mut host, first, _) = online();
    let mut bundle = PayloadBundle::new();
    bundle
        .push(&first_channel, &Counter { counter: 1 })
        .unwrap()
        .push(&second_channel, &Counter { counter: 2 })
        .unwrap();
    assert_eq!(
        bundle.send(&mut host, first),
        Ok(PayloadAccepted::Queued)
    );
    assert_eq!(
        recorded(&host),
        [
            entry(first, "test:first", vec![1]),
            entry(first, "test:second", vec![2]),
        ]
    );
}

#[test]
fn a_bundle_the_load_did_not_hand_out_a_token_for_is_refused_whole() {
    let (first_channel, second_channel) = install();
    let (mut host, first, _) = online();
    let mut bundle = PayloadBundle::new();
    bundle
        .push(&stale(&first_channel), &Counter { counter: 1 })
        .unwrap()
        .push(&second_channel, &Counter { counter: 2 })
        .unwrap();
    let stale_token = PayloadSendError::StaleToken(PayloadId("test:first".into()));
    assert_eq!(bundle.send(&mut host, first), Err(stale_token.clone()));
    assert_eq!(bundle.send_to_all(&mut host), Err(stale_token));
    assert!(host.payloads.is_empty(), "nothing is sent in part");
}

#[test]
fn an_aborted_transaction_keeps_no_send_and_a_commit_keeps_it() {
    let (first_channel, _) = install();
    let (mut host, first, _) = online();
    let value = Counter { counter: 9 };
    let aborted = host.transaction(|server, _| {
        first_channel.send(server, first, &value)?;
        Err::<(), PayloadSendError>(PayloadSendError::StaleEpoch)
    });
    assert_eq!(
        aborted,
        Err(crate::TransactionError::Aborted(
            PayloadSendError::StaleEpoch
        ))
    );
    assert!(host.payloads.is_empty());
    let committed = host.transaction(|server, _| first_channel.send(server, first, &value));
    assert_eq!(committed, Ok(PayloadAccepted::Queued));
    assert_eq!(recorded(&host), [entry(first, "test:first", vec![9])]);
}
