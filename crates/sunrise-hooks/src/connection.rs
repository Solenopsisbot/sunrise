//! The window's connection to a server (docs/layers.md, "How a Sunrise crate plugs in"): what
//! [`crate::Hooks`] hears as one starts, lets the player in and closes, and how a crate has the game
//! connect again after one was lost. The engine shows the Disconnected screen, its line and its
//! Cancel button, and makes the connection; the crate decides whether, when and what the line says.
//!
//! Each connection over the network is one session: [`crate::Hooks::connecting`], at most one
//! [`crate::Hooks::joined`], then exactly one of [`crate::Hooks::left`] or [`crate::Hooks::ended`],
//! however it closes and whatever screen follows. A world the window plays itself (single player,
//! its own LAN world) is no such session and calls none of them.

/// A server the window connects to over the network.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Server {
    /// As the player gave it: `host`, `host:port`, an invite code.
    pub address: String,
    /// The player name it connects with.
    pub name: String,
    /// Found on the local network (the server list's LAN worlds).
    pub lan: bool,
}

impl Server {
    pub fn new(address: impl Into<String>, name: impl Into<String>, lan: bool) -> Self {
        Self {
            address: address.into(),
            name: name.into(),
            lan,
        }
    }
}

/// How a connection closed when it wasn't lost ([`crate::Hooks::left`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Left {
    /// The player disconnected (the pause screen's Disconnect, a command or tool that leaves).
    Disconnected,
    /// The game closed while connected: its window, or the quit it was asked for.
    Quit,
    /// The server sent the window on to another server (`ClientboundTransferPacket`):
    /// [`crate::Hooks::connecting`] follows at once.
    Transferred,
}

/// What ended a connection the player didn't leave ([`Ended::by`]). The category
/// alone does not say whether to retry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum By {
    /// The connection itself: it couldn't be made, timed out or was lost.
    Connection,
    /// The server, or a refusal on the way in: a kick, a ban, a full or stopping server.
    Server,
    /// This client: a step the join needs failed or was declined (a required resource pack, the
    /// code of conduct), or a mod disconnected.
    Client,
}

/// How a connection ended when the player didn't leave ([`crate::Hooks::ended`]).
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Ended<'a> {
    /// The reason, as the Disconnected screen shows it, in the player's language.
    pub reason: &'a str,
    /// Its translation key when it had one (`multiplayer.disconnect.kicked`), whatever language
    /// the text is in.
    pub key: Option<&'a str>,
    /// What ended it.
    pub by: By,
}

impl<'a> Ended<'a> {
    pub fn new(reason: &'a str, key: Option<&'a str>, by: By) -> Self {
        Self { reason, key, by }
    }
}

/// What a crate answers while the Disconnected screen offers to connect again
/// ([`crate::Hooks::retry`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Retry {
    /// Not yet: the line the screen shows under the reason, above its Cancel button.
    Wait(String),
    /// Connect to this server now.
    Now(Server),
}

/// What a known disconnect reason says about connecting again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EndKind {
    /// A kick, a ban or another refusal: connecting again won't help.
    Refused,
    /// The server is away or full for a while: connecting again may work.
    Unavailable,
}

impl EndKind {
    /// Whether connecting again may work.
    pub fn may_retry(self) -> bool {
        match self {
            Self::Refused => false,
            Self::Unavailable => true,
        }
    }
}

/// One known disconnect reason: a translation key's prefix, a lowercase English phrase of a plain
/// reason, or both.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct EndRule {
    pub key: Option<&'static str>,
    pub phrase: Option<&'static str>,
    pub kind: EndKind,
}

/// The one table of known disconnect reasons. The refusals stay first: a plain reason that matches
/// both kinds is a refusal.
pub const END_RULES: &[EndRule] = &[
    // Refused: kicks, bans, whitelists, version refusals, the account's session
    // refusals (`disconnect.loginFailedInfo.*` but the unreachable session
    // servers, the server's failed username check, joining an online-mode
    // server without an account) and Sunrise's own refusals.
    EndRule {
        key: Some("multiplayer.disconnect.banned"),
        phrase: Some("ban"),
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("multiplayer.disconnect.ip_banned"),
        phrase: None,
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("multiplayer.disconnect.kicked"),
        phrase: Some("kick"),
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("multiplayer.disconnect.not_whitelisted"),
        phrase: Some("white-list"),
        kind: EndKind::Refused,
    },
    EndRule {
        key: None,
        phrase: Some("whitelist"),
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("multiplayer.disconnect.incompatible"),
        phrase: Some("incompatible"),
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("multiplayer.disconnect.outdated_client"),
        phrase: Some("outdated"),
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("multiplayer.disconnect.outdated_server"),
        phrase: None,
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("multiplayer.disconnect.duplicate_login"),
        phrase: Some("another location"),
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("sunrise.multiplayer.not_signed_in"),
        phrase: Some("online mode"),
        kind: EndKind::Refused,
    },
    EndRule {
        key: None,
        phrase: Some("microsoft account"),
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("sunrise.multiplayer.invalid_address"),
        phrase: Some("invalid server address"),
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("disconnect.loginFailedInfo.invalidSession"),
        phrase: Some("invalid session"),
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("disconnect.loginFailedInfo.insufficientPrivileges"),
        phrase: Some("multiplayer is disabled"),
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("disconnect.loginFailedInfo.userBanned"),
        phrase: None,
        kind: EndKind::Refused,
    },
    EndRule {
        key: Some("multiplayer.disconnect.unverified_username"),
        phrase: Some("failed to verify username"),
        kind: EndKind::Refused,
    },
    // Unavailable: the server going away for a while — vanilla's shutdown and
    // time-out reasons, a full server, a slow login, the server's own session
    // servers being down, and restart messages.
    EndRule {
        key: Some("multiplayer.disconnect.server_shutdown"),
        phrase: Some("server closed"),
        kind: EndKind::Unavailable,
    },
    EndRule {
        key: None,
        phrase: Some("restart"),
        kind: EndKind::Unavailable,
    },
    EndRule {
        key: Some("multiplayer.disconnect.server_full"),
        phrase: Some("the server is full"),
        kind: EndKind::Unavailable,
    },
    EndRule {
        key: Some("multiplayer.disconnect.slow_login"),
        phrase: Some("took too long to log in"),
        kind: EndKind::Unavailable,
    },
    EndRule {
        key: Some("multiplayer.disconnect.authservers_down"),
        phrase: Some("authentication servers"),
        kind: EndKind::Unavailable,
    },
    EndRule {
        key: Some("disconnect.loginFailedInfo.serversUnavailable"),
        phrase: None,
        kind: EndKind::Unavailable,
    },
    EndRule {
        key: Some("disconnect.timeout"),
        phrase: Some("timed out"),
        kind: EndKind::Unavailable,
    },
];

/// What a reason's translation key says, by prefix, so its variants
/// (`multiplayer.disconnect.banned.expiration`) share the base's kind.
pub fn classify_key(key: &str) -> Option<EndKind> {
    END_RULES
        .iter()
        .find(|rule| rule.key.is_some_and(|prefix| key.starts_with(prefix)))
        .map(|rule| rule.kind)
}

/// What a plain reason's English text says, for reasons without a known key.
pub fn classify_text(reason: &str) -> Option<EndKind> {
    let reason = reason.to_lowercase();
    END_RULES
        .iter()
        .find(|rule| rule.phrase.is_some_and(|phrase| reason.contains(phrase)))
        .map(|rule| rule.kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_come_first_and_phrases_are_lowercase() {
        assert!(END_RULES.is_sorted_by_key(|rule| rule.kind == EndKind::Unavailable));
        for phrase in END_RULES.iter().filter_map(|rule| rule.phrase) {
            assert_eq!(phrase, phrase.to_lowercase());
        }
        assert_eq!(
            classify_text("Banned during a server restart"),
            Some(EndKind::Refused)
        );
    }

    #[test]
    fn unknown_reasons_have_no_kind() {
        assert_eq!(classify_key(""), None);
        assert_eq!(classify_key("made.up.key"), None);
        assert_eq!(classify_text("Go away"), None);
        assert_eq!(
            classify_key("multiplayer.disconnect.banned.expiration"),
            Some(EndKind::Refused)
        );
    }
}
