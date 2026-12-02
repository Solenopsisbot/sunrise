//! A menu opening as an attachment holder: state that lives exactly as long as the opening
//! (NeoForge's `AbstractContainerMenu` fields of a mod's own menu class).
use crate::{AttachmentHolder, Holder, MenuRef};

impl MenuRef {
    /// The attachment holder of this opening.
    ///
    /// An [`AttachmentType`](crate::AttachmentType) reads and writes this opening's own value
    /// with it, and the game drops that value when the opening ends for any reason: the menu
    /// closed, was replaced, or its player left, changed level or was torn down. Two openings
    /// differ even when the window id is reused, and a handle to an opening that ended reads
    /// and writes nothing ([`AttachmentError::MissingHolder`](crate::AttachmentError::MissingHolder)).
    ///
    /// Never saved. A key with a sync codec is refused on it
    /// ([`AttachmentError::UnsyncedHolder`](crate::AttachmentError::UnsyncedHolder)): a menu
    /// opening's identity is per holder, so its state does not travel to the viewer as an
    /// attachment. Send what a screen needs through the menu itself.
    pub fn holder(self) -> Holder {
        Holder::Menu {
            window: self.window,
            opening: self.generation,
        }
    }

    /// This opening as the scoped attachment identity a retained token keeps
    /// ([`AttachmentHolder::Menu`](crate::AttachmentHolder::Menu)).
    pub fn attachment_holder(self) -> AttachmentHolder {
        AttachmentHolder::Menu(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EntityRef, WorldEpoch};

    #[test]
    fn a_menu_handle_is_its_openings_attachment_holder() {
        let player = crate::__private::game::player_ref(EntityRef::new(WorldEpoch::new(43), 29), 7);
        let menu = crate::__private::game::menu_ref(player, -2, 0x99);
        assert_eq!(
            menu.holder(),
            Holder::Menu {
                window: -2,
                opening: 0x99,
            }
        );
        assert_eq!(menu.attachment_holder(), AttachmentHolder::Menu(menu));
    }
}
