//! A menu opening as an attachment holder whose state lives exactly as long as the opening.
use crate::{AttachmentHolder, Holder, MenuRef};

impl MenuRef {
    /// The attachment holder of this opening on either side; never saved, dropped on close or replacement, and synced keys reach its viewer only.
    pub fn holder(self) -> Holder {
        Holder::Menu {
            window: self.window,
            opening: self.generation,
        }
    }

    /// This opening as the scoped attachment identity ([`AttachmentHolder::Menu`](crate::AttachmentHolder::Menu)).
    pub fn attachment_holder(self) -> AttachmentHolder {
        AttachmentHolder::Menu(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PlayerRecord, WorldEpoch};

    #[test]
    fn a_menu_handle_is_its_openings_attachment_holder() {
        let player = crate::__private::game::player_ref(
            WorldEpoch::new(43),
            PlayerRecord::new(29).unwrap(),
            7,
        );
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
