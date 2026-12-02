//! The payload sends fake: the token check a typed send runs first, and the entries a send would
//! have put on each player's connection.
use super::FakeHost;
use crate::prelude::{PayloadsBackendMut, PayloadsServerHost, PayloadTokensHost};
use crate::{
    PAYLOAD_BUNDLE_LIMIT, PayloadAccepted, PayloadBundle, PayloadBytes, PayloadId,
    PayloadSendError, PayloadToken, PlayerRef,
};

// no wire: in-process testing harness state, not a mod boundary payload.
/// One entry a send queued: the player's connection, the registered channel, and the exact
/// application bytes. A bundle is one entry per entry, in bundle order. Read them after the call,
/// the way a test reads [`FakeHost::sounds`]; an aborted transaction puts the list back.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FakePayload {
    /// The player the bytes were queued to.
    pub player: PlayerRef,
    /// The registered channel they were queued on.
    pub id: PayloadId,
    /// The body, before any framing.
    pub bytes: Vec<u8>,
}

impl FakeHost {
    /// The bundle's entries after the engine boundary's one-time checks: the size limit, every
    /// typed token against this load, and the `Droppable` refusal. A bundle the game would refuse
    /// records nothing here either.
    fn validate_payload_bundle(
        &self,
        bundle: &PayloadBundle,
    ) -> Result<Vec<(PayloadId, Vec<u8>)>, PayloadSendError> {
        let entries = crate::payload::bundled_payloads(bundle);
        if entries.len() > PAYLOAD_BUNDLE_LIMIT {
            return Err(PayloadSendError::BundleTooLarge {
                count: entries.len() as u64,
                limit: PAYLOAD_BUNDLE_LIMIT as u64,
            });
        }
        let mut checked = Vec::with_capacity(entries.len());
        for (id, bytes, token) in entries {
            if let Some(token) = token {
                self.check_payload_token(token)?;
            }
            if crate::parts::payload_drop_counts(id).is_some() {
                return Err(PayloadSendError::DroppableInBundle(id.clone()));
            }
            checked.push((id.clone(), bytes.to_vec()));
        }
        Ok(checked)
    }

    /// Append `entries` for `player`; `false` (and nothing recorded) for a player no longer online.
    fn record_payload_entries(
        &mut self,
        player: PlayerRef,
        entries: Vec<(PayloadId, Vec<u8>)>,
    ) -> bool {
        if self.players.resolve(player).is_none() {
            return false;
        }
        self.payloads
            .extend(entries.into_iter().map(|(id, bytes)| FakePayload {
                player,
                id,
                bytes,
            }));
        true
    }
}

impl PayloadTokensHost for FakeHost {
    /// The installed load answers, as the engine's host does: no payloads installed means every
    /// token is `StaleToken`.
    fn check_payload_token(&self, token: &PayloadToken) -> Result<(), PayloadSendError> {
        crate::parts::check_payload_token(token)
    }
}

impl PayloadsBackendMut for FakeHost {
    /// Records `(player, id, bytes)` and answers `Queued`; a `PlayerRef` this fake no longer has
    /// online answers `StaleEpoch` and records nothing, as the game does.
    fn player_send_payload(
        &mut self,
        player: PlayerRef,
        id: &PayloadId,
        bytes: PayloadBytes,
    ) -> Result<PayloadAccepted, PayloadSendError> {
        if self.players.resolve(player).is_none() {
            return Err(PayloadSendError::StaleEpoch);
        }
        self.payloads.push(FakePayload {
            player,
            id: id.clone(),
            bytes: bytes.0,
        });
        Ok(PayloadAccepted::Queued)
    }
    fn player_send_bundled_payloads(
        &mut self,
        player: PlayerRef,
        bundle: &PayloadBundle,
    ) -> Result<PayloadAccepted, PayloadSendError> {
        let entries = self.validate_payload_bundle(bundle)?;
        if !self.record_payload_entries(player, entries) {
            return Err(PayloadSendError::StaleEpoch);
        }
        Ok(PayloadAccepted::Queued)
    }
}

impl PayloadsServerHost for FakeHost {
    /// The one-player write per player, skipping and not counting a refusal.
    fn players_send_payload(
        &mut self,
        players: &[PlayerRef],
        id: &PayloadId,
        bytes: PayloadBytes,
    ) -> u32 {
        players
            .iter()
            .filter(|player| self.player_send_payload(**player, id, bytes.clone()).is_ok())
            .count() as u32
    }
    /// Validated once, then the one-player write per player, skipping and not counting a refusal.
    fn send_bundled_payloads(
        &mut self,
        players: &[PlayerRef],
        bundle: &PayloadBundle,
    ) -> Result<u32, PayloadSendError> {
        let entries = self.validate_payload_bundle(bundle)?;
        Ok(players
            .iter()
            .filter(|player| self.record_payload_entries(**player, entries.clone()))
            .count() as u32)
    }
}

#[cfg(test)]
mod tests {
    use crate::prelude::PayloadTokensHost;
    use crate::{PayloadDirection, PayloadId, PayloadProtocol, PayloadToken};

    #[test]
    fn a_token_is_stale_when_this_load_has_no_payloads_installed() {
        struct Restore(Option<&'static crate::parts::Installed>);
        impl Drop for Restore {
            fn drop(&mut self) {
                crate::parts::TEST_PARTS.set(self.0);
            }
        }
        let _restore = Restore(crate::parts::TEST_PARTS.replace(None));
        let token = PayloadToken::new(
            PayloadId("test:down".into()),
            0,
            1,
            PayloadProtocol::Play,
            PayloadDirection::ToClient,
            0,
        );
        assert_eq!(
            super::FakeHost::new().check_payload_token(&token),
            Err(crate::PayloadSendError::StaleToken(token.id.clone()))
        );
    }
}
