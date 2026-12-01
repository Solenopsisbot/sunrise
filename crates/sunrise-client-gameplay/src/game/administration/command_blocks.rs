//! Command blocks: `CommandBlock`'s placement (`setPlacedBy`), its scheduled
//! tick (`execute`, `executeChain`), `BaseCommandBlock.performCommand`
//! through the command system with the block's output, and
//! `CommandBlockEditScreen` with what `handleSetCommandBlock` does with it.
use super::Screen;
#[allow(unused_imports)]
use sunrise_client::{
    chat::Commands,
    hud::{HudBatch, rgba},
    screen_draw::Measure,
    ui,
};
#[allow(unused_imports)]
use sunrise_game_data::text::Text;
#[allow(unused_imports)]
use sunrise_level::{
    command_block::{CommandBlock, Mode},
    containers::BlockEntity,
};
use sunrise_protocol::packets::play::{self, Serverbound as S};
use winit::keyboard::KeyCode;

#[allow(unused_imports)]
pub(in crate::game) use sunrise_client_gameplay::command_block_screen::{
    Button, CommandBlockFocus, CommandBlockScreen, previous_y,
};
#[allow(unused_imports)]
pub(in crate::game) use sunrise_gameplay_common::command_blocks::{
    CommandBlockEdit, CommandBlockTransition, analog_signal, command_block_mut, conditional,
    facing_step, facing_yaw, mark_condition_met, offset, set_powered, state_of,
};

pub(in crate::game) use super::command_blocks_common::Pos;

#[cfg(feature = "client")]
impl crate::game::ClientGame<'_> {
    /// `CommandBlock.useWithoutItem` on a server's client, which opens the
    /// screen itself (`Player.openCommandBlock`) while the server only
    /// answers the click: the block at `pos`, when it is a command block the
    /// player may edit.
    pub(in crate::game::client_side) fn open_command_block_if_editable(&mut self, pos: Pos) {
        let is_command_block = self
            .common
            .block_state_at(pos)
            .is_some_and(|state| Mode::of_block(&state.name).is_some());
        if is_command_block && self.common.can_use_game_master_blocks() {
            self.open_command_block(pos);
        }
    }
    /// The `BaseCommandBlock` an edit screen shows: the block entity's or the
    /// minecart's.
    pub(in crate::game::client_side) fn edit_base(
        &self,
        s: &CommandBlockScreen,
    ) -> Option<&CommandBlock> {
        match s.cart {
            Some(id) => self
                .common
                .entities
                .carts
                .iter()
                .find(|c| c.core.id == id)
                .map(|c| &c.command),
            None => self.common.command_block(s.pos),
        }
    }
    #[inline(always)]
    pub(in crate::game::client_side) fn command_block_open_at(&self, pos: Pos) -> bool {
        self.client
            .command_block_screen
            .0
            .as_ref()
            .is_some_and(|s| s.cart.is_none() && s.pos == pos)
    }
    /// `ClientPacketListener.handleBlockEntityData` then
    /// `CommandBlockEditScreen.updateGui`: new data for the command block the
    /// edit screen shows refreshes its fields. The mode and conditional live in
    /// the block state here (vanilla's `CommandBlockEntity.Mode`).
    pub(in crate::game::client_side) fn command_block_data_arrived(&mut self, pos: Pos) {
        if self
            .client
            .command_block_screen
            .0
            .as_ref()
            .is_none_or(|s| s.cart.is_some() || s.pos != pos)
        {
            return;
        }
        let state = self.common.block_state_at(pos).map(|s| {
            (
                Mode::of_block(&s.name).unwrap_or(Mode::Redstone),
                conditional(s),
            )
        });
        let block = self.common.command_block(pos).cloned();
        let m = Measure(&self.client.gui.atlas.font);
        let c = Commands {
            dispatcher: super::chat::chat_tree(&self.client.remote),
            registries: &self.common.ui.registries,
        };
        let Some(screen) = self.client.command_block_screen.0.as_mut() else {
            return;
        };
        if let Some((mode, conditional)) = state {
            screen.mode = mode;
            screen.conditional = conditional;
        }
        if let Some(block) = block {
            screen.command.suggest_command(&m, &c, &block.command);
            screen.track_output = block.track_output;
            screen.auto = block.auto;
            screen.show_previous(&block);
        }
    }

    /// `LocalPlayer.openCommandBlock`.
    pub(in crate::game::client_side) fn open_command_block(&mut self, pos: Pos) {
        let Some(block) = self.common.command_block(pos).cloned() else {
            return;
        };
        let Some(state) = self.common.block_state_at(pos) else {
            return;
        };
        let mode = Mode::of_block(&state.name).unwrap_or(Mode::Redstone);
        self.open_edit_screen(pos, None, block, mode, conditional(state));
    }
    /// The screen over `block`: a command block's at `pos`, or a minecart's.
    pub(in crate::game) fn open_edit_screen(
        &mut self,
        pos: Pos,
        cart: Option<u32>,
        block: CommandBlock,
        mode: Mode,
        conditional: bool,
    ) {
        let (w, h) = self.gui_size();
        let m = Measure(&self.client.gui.atlas.font);
        let c = Commands {
            dispatcher: super::chat::chat_tree(&self.client.remote),
            registries: &self.common.ui.registries,
        };
        let screen = CommandBlockScreen::new(
            &m,
            &c,
            (w, h),
            (pos, cart),
            &block,
            (mode, conditional),
            self.client.settings.auto_suggestions,
            std::time::Instant::now(),
        );
        self.client.command_block_screen.0 = Some(screen);
        self.set_screen(Screen::CommandBlock);
        self.capture(false);
    }
    pub(in crate::game::client_side) fn close_command_block(&mut self) {
        self.client.command_block_screen.0 = None;
        self.set_screen(Screen::Playing);
        self.capture(true);
    }
    pub(in crate::game::client_side) fn draw_command_block(&mut self, batch: &mut HudBatch) {
        let Some(s) = self.client.command_block_screen.0.as_ref() else {
            self.draw_screen_phase(batch, sunrise_client::screen_draw::RenderPhase::Background);
            self.draw_screen_phase(batch, sunrise_client::screen_draw::RenderPhase::Foreground);
            return;
        };
        // AbstractCommandBlockEditScreen.tick: the block (or the cart) is gone.
        if self.edit_base(s).is_none() {
            self.draw_screen_phase(batch, sunrise_client::screen_draw::RenderPhase::Background);
            self.draw_screen_phase(batch, sunrise_client::screen_draw::RenderPhase::Foreground);
            self.close_command_block();
            return;
        }
        // AbstractCommandBlockEditScreen: `GameNarrator.NO_TITLE`; its usage
        // is the suggestions' while they show (`getUsageNarration`).
        let usage = s.command.suggestions_usage();
        sunrise_client::widgets::begin_screen(|| {
            let info = sunrise_client::widgets::ScreenInfo::new("command_block", "");
            match usage {
                Some(key) => info.usage(super::screen_info::tr(key, &[])),
                None => info,
            }
        });
        let atlas = &self.client.gui.atlas;
        let (w, h) = (batch.width, batch.height);
        let mid = (w / 2.0).floor();
        // Screen.extractBackground of an isInGameUi screen: the dimmed world,
        // with no blur and no menu background.
        batch.fill_gradient(
            atlas,
            (0.0, 0.0, w, h),
            rgba(0x10, 0x10, 0x10, 0xC0),
            rgba(0x10, 0x10, 0x10, 0xD0),
        );
        self.draw_deferred_subtitles(batch);
        self.draw_screen_phase(batch, sunrise_client::screen_draw::RenderPhase::Background);
        let title = Text::translate("advMode.setCommand", &[]);
        let tw = atlas.font.width_text(&title);
        batch.text_styled(
            atlas,
            &title,
            (mid - tw / 2.0).floor(),
            20.0,
            u32::MAX,
            true,
        );
        let grey = rgba(160, 160, 160, 255);
        let label = Text::translate("advMode.command", &[]);
        batch.text_styled(atlas, &label, mid - 149.0, 40.0, grey, true);
        let s = self.client.command_block_screen.0.as_mut().unwrap();
        let cart = s.cart.is_some();
        if !s.previous.value.is_empty() {
            let label = Text::translate("advMode.previousOutput", &[]);
            // 75 + 5 * 9 + 1 + getPreviousY() - 135, then the label's 4.
            let y = 125.0 + previous_y(s.cart.is_some()) - 135.0;
            batch.text_styled(atlas, &label, mid - 149.0, y, grey, true);
            s.previous.draw(batch, atlas, None);
        }
        let s = self.client.command_block_screen.0.as_ref().unwrap();
        let fallback;
        let buttons = match self.built_command_block(w, h) {
            Some(layout) => &layout.buttons,
            None => {
                fallback = CommandBlockScreen::buttons(w, h, cart);
                &fallback
            }
        };
        for &(b, x, y, bw) in buttons {
            let hover = ui::hovered(self.client.cursor, x, y, bw, 20.0);
            let btn_tag = match b {
                Button::Output => 1,
                Button::Mode => 2,
                Button::Conditional => 3,
                Button::Auto => 4,
                Button::Done => 5,
                Button::Cancel => 6,
            };
            sunrise_client::widgets::with_native_action(btn_tag, || {
                ui::button_as(
                    batch,
                    atlas,
                    [x, y, bw, 20.0],
                    &s.label(b),
                    true,
                    hover,
                    None,
                    |rect| s.narration(b, rect, &super::screen_info::tr),
                );
            });
        }
        // The command box, then its suggestions over the widgets: the build
        // made it at this size.
        let m = Measure(&atlas.font);
        let mouse = (
            self.client.cursor.0.floor() as i32,
            self.client.cursor.1.floor() as i32,
        );
        let blink = s.opened.elapsed().as_millis() as u64;
        // The command box is added first.
        let mark = sunrise_client::widgets::narratables_mark();
        let s = self.client.command_block_screen.0.as_mut().unwrap();
        let draws = s.command.draw(&m, mouse, blink, 0);
        sunrise_client::widgets::move_narratables(mark, 0);
        let tooltip = sunrise_client::widgets::with_native_action(0, || {
            sunrise_client::screen_draw::paint(batch, atlas, &draws)
        });
        self.draw_screen_phase(batch, sunrise_client::screen_draw::RenderPhase::Foreground);
        sunrise_client::screen_draw::paint_tooltip(batch, atlas, &draws, tooltip);
    }
    /// The wheel over the suggestion list (`CommandSuggestions.mouseScrolled`).
    pub(in crate::game::client_side) fn command_block_scroll(&mut self, amount: f32) -> bool {
        let mouse = (
            self.client.cursor.0.floor() as i32,
            self.client.cursor.1.floor() as i32,
        );
        self.client
            .command_block_screen
            .0
            .as_mut()
            .is_some_and(|s| s.command.scroll(mouse, f64::from(amount)))
    }
    /// The command box's completion request for an `ask_server` node.
    pub(in crate::game) fn command_block_suggestion_request(&mut self) -> Option<(i32, String)> {
        self.client
            .command_block_screen
            .0
            .as_mut()?
            .command
            .take_request()
    }
    /// The server's completions for the command box's `ask_server` request.
    pub(in crate::game::client_side) fn command_block_server_suggestions(
        &mut self,
        id: i32,
        range: (usize, usize),
        list: Vec<(String, Option<String>)>,
    ) {
        let Some(mut s) = self.client.command_block_screen.0.take() else {
            return;
        };
        let m = Measure(&self.client.gui.atlas.font);
        let c = Commands {
            dispatcher: super::chat::chat_tree(&self.client.remote),
            registries: &self.common.ui.registries,
        };
        s.command.server_suggestions(&m, &c, id, range, list);
        self.client.command_block_screen.0 = Some(s);
    }
    pub(in crate::game) fn command_block_press_child(
        &mut self,
        tag: u64,
        mapped_cursor: (f32, f32),
    ) -> bool {
        let Some(mut s) = self.client.command_block_screen.0.take() else {
            return false;
        };
        if tag == 0 {
            let m = Measure(&self.client.gui.atlas.font);
            let c = Commands {
                dispatcher: super::chat::chat_tree(&self.client.remote),
                registries: &self.common.ui.registries,
            };
            let (x, y) = (f64::from(mapped_cursor.0), f64::from(mapped_cursor.1));
            let double_click = s.command.live_double_click(x, y);
            let handled = s.command.click(&m, &c, x, y, double_click);
            // The command box's own action: pressing it focuses it
            // (`Screen.setFocused`), so typing resumes there.
            s.set_focus(CommandBlockFocus::Command);
            self.client.command_block_screen.0 = Some(s);
            return handled;
        }
        // A button pressed takes the focus from the command box
        // (`AbstractContainerEventHandler.setFocused`).
        s.set_focus(CommandBlockFocus::Button);
        match tag {
            1 => {
                self.play_audio_button_click();
                s.track_output = !s.track_output;
                if let Some(block) = self.edit_base(&s) {
                    s.show_previous(block);
                }
            }
            2 => {
                self.play_audio_button_click();
                s.mode = s.mode.next();
            }
            3 => {
                self.play_audio_button_click();
                s.conditional = !s.conditional;
            }
            4 => {
                self.play_audio_button_click();
                s.auto = !s.auto;
            }
            5 => {
                self.play_audio_button_click();
                self.set_command_block(&s);
                self.close_command_block();
                return true;
            }
            6 => {
                self.play_audio_button_click();
                self.close_command_block();
                return true;
            }
            _ => {
                self.client.command_block_screen.0 = Some(s);
                return false;
            }
        }
        self.client.command_block_screen.0 = Some(s);
        true
    }
    pub(in crate::game::client_side) fn command_block_click(&mut self) -> bool {
        let Some(mut s) = self.client.command_block_screen.0.take() else {
            return false;
        };
        // CommandSuggestions.mouseClicked first, then the command box.
        {
            let m = Measure(&self.client.gui.atlas.font);
            let c = Commands {
                dispatcher: super::chat::chat_tree(&self.client.remote),
                registries: &self.common.ui.registries,
            };
            let (x, y) = (
                f64::from(self.client.cursor.0),
                f64::from(self.client.cursor.1),
            );
            let double_click = s.command.live_double_click(x, y);
            let on_command = s.command.input.contains(x, y);
            if s.command.click(&m, &c, x, y, double_click) {
                // `Screen.setFocused`: a click on the box focuses it, a
                // suggestion leaves the focused child alone.
                if on_command {
                    s.set_focus(CommandBlockFocus::Command);
                }
                self.client.command_block_screen.0 = Some(s);
                return true;
            }
        }
        // The read-only previous output box takes the focus (`setFocused`)
        // but not the typing.
        let previous = s.previous();
        if self.client.cursor.0 >= previous[0]
            && self.client.cursor.1 >= previous[1]
            && self.client.cursor.0 < previous[0] + previous[2]
            && self.client.cursor.1 < previous[1] + previous[3]
        {
            s.previous
                .click(&self.client.gui.atlas, self.client.cursor.0, false, false);
            s.set_focus(CommandBlockFocus::Previous);
            self.client.command_block_screen.0 = Some(s);
            return true;
        }
        let size = self
            .client
            .renderer
            .0
            .as_ref()
            .map_or([1, 1], |r| [r.config.width, r.config.height]);
        let b = HudBatch::new(size, self.client.settings.gui_scale_inputs());
        let fallback;
        let buttons = match self.built_command_block(b.width, b.height) {
            Some(layout) => &layout.buttons,
            None => {
                fallback = CommandBlockScreen::buttons(b.width, b.height, s.cart.is_some());
                &fallback
            }
        };
        let hit = buttons
            .iter()
            .find(|(_, x, y, bw)| ui::hovered(self.client.cursor, *x, *y, *bw, 20.0))
            .map(|b| b.0);
        if hit.is_some() {
            self.play_audio_button_click();
            // The pressed button is the screen's focused child
            // (`Screen.mouseClicked` -> `setFocused`).
            s.set_focus(CommandBlockFocus::Button);
        }
        match hit {
            Some(Button::Output) => {
                s.track_output = !s.track_output;
                if let Some(block) = self.edit_base(&s) {
                    s.show_previous(block);
                }
            }
            Some(Button::Mode) => s.mode = s.mode.next(),
            Some(Button::Conditional) => s.conditional = !s.conditional,
            Some(Button::Auto) => s.auto = !s.auto,
            Some(Button::Done) => {
                self.set_command_block(&s);
                self.close_command_block();
                return true;
            }
            Some(Button::Cancel) => {
                self.close_command_block();
                return true;
            }
            None => {}
        }
        self.client.command_block_screen.0 = Some(s);
        hit.is_some()
    }
    /// `AbstractCommandBlockEditScreen.keyPressed`'s `CommandSuggestions`
    /// step, run before the screen's focus navigation: an open list takes
    /// Tab, Shift+Tab, Up and Down, and Escape hides it. Tab on the closed
    /// list of an edit screen (`allowHiding`) leaves the key to the screen.
    pub(in crate::game::client_side) fn command_block_suggestions_key(
        &mut self,
        key: KeyCode,
    ) -> bool {
        let shift = self.has_shift_down();
        let Some(mut s) = self.client.command_block_screen.0.take() else {
            return false;
        };
        let m = Measure(&self.client.gui.atlas.font);
        let c = Commands {
            dispatcher: super::chat::chat_tree(&self.client.remote),
            registries: &self.common.ui.registries,
        };
        let handled = s.command.suggestions_key(&m, &c, key, shift);
        self.client.command_block_screen.0 = Some(s);
        handled
    }
    /// Whether the command box is the screen's focused child: the only box
    /// that takes typed text (`EditBox.canConsumeInput`).
    pub(in crate::game::client_side) fn command_block_field_focused(&self) -> bool {
        self.client
            .command_block_screen
            .0
            .as_ref()
            .is_some_and(|s| s.command.input.focused)
    }
    /// `Screen.setFocused` when the keyboard's focus lands on `target`: the
    /// box or button it landed on takes the focus, so a button blurs the
    /// command box and typed text stops editing the command.
    pub(in crate::game::client_side) fn command_block_focus_target(
        &mut self,
        target: sunrise_client::widgets::Target,
    ) {
        let Some(s) = self.client.command_block_screen.0.as_mut() else {
            return;
        };
        let focus = s.focus_of(target.rect);
        s.set_focus(focus);
    }
    /// `AbstractCommandBlockEditScreen.init`'s `addWidget` order for the
    /// keyboard: the command box, the previous output box, then the buttons.
    /// The suggestion list is not a child (`CommandSuggestions` is separate).
    pub(in crate::game::client_side) fn command_block_tab_rank(
        &self,
        target: sunrise_client::widgets::Target,
    ) -> i32 {
        let Some(s) = self.client.command_block_screen.0.as_ref() else {
            return 2;
        };
        match s.focus_of(target.rect) {
            CommandBlockFocus::Command => 0,
            CommandBlockFocus::Previous => 1,
            CommandBlockFocus::Button => 2,
        }
    }
    /// A key pressed on the command block screen after its suggestions and
    /// the screen's focus navigation: Enter is Done, Escape cancels, and the
    /// focused child (the command box, the read-only previous output box, or
    /// a button) has its own keys, with the edit shortcut it makes and the
    /// text it types.
    pub(in crate::game::client_side) fn command_block_key_code(
        &mut self,
        key: KeyCode,
        shortcut: Option<sunrise_client::clipboard::EditShortcut>,
        text: Option<&str>,
    ) -> bool {
        let ctrl = self.has_control_down_with_quirk();
        let shift = self.has_shift_down();
        // Windows' AltGr is Ctrl+Alt, and its characters still type.
        let types_text = self.types_text();
        let Some(mut s) = self.client.command_block_screen.0.take() else {
            return false;
        };
        let m = Measure(&self.client.gui.atlas.font);
        let c = Commands {
            dispatcher: super::chat::chat_tree(&self.client.remote),
            registries: &self.common.ui.registries,
        };
        let handled = match key {
            KeyCode::Escape | KeyCode::Enter | KeyCode::NumpadEnter => true,
            // The previous output box is read-only: it keeps the caret keys
            // and copy, but no edit changes it.
            _ if s.previous.focused => {
                if let Some(shortcut) = shortcut {
                    s.previous.shortcut(shortcut, &mut self.client.clipboard.0);
                    true
                } else {
                    s.previous.key(key, ctrl, shift)
                }
            }
            // A focused button has the screen's focus: the command box hears
            // none of its edit keys.
            _ if !s.command.input.focused => false,
            _ => {
                if let Some(shortcut) = shortcut {
                    s.command
                        .shortcut(&m, &c, shortcut, &mut self.client.clipboard.0);
                    true
                } else {
                    s.command.field_key(&m, &c, key, shift, ctrl)
                }
            }
        };
        self.client.command_block_screen.0 = Some(s);
        if !handled
            && types_text
            && let Some(text) = text
        {
            self.command_block_type(text);
        }
        match key {
            KeyCode::Escape => self.close_command_block(),
            KeyCode::Enter | KeyCode::NumpadEnter => {
                if let Some(s) = self.client.command_block_screen.0.take() {
                    self.set_command_block(&s);
                }
                self.close_command_block();
            }
            _ => {}
        }
        handled
    }
    /// Characters typed into the command box (`StringUtil.isAllowedChatCharacter`).
    pub(in crate::game::client_side) fn command_block_type(&mut self, typed: &str) {
        let allowed: String = typed
            .chars()
            .filter(|&c| c != '\u{a7}' && c >= ' ' && c != '\u{7f}')
            .collect();
        if allowed.is_empty() {
            return;
        }
        let Some(mut s) = self.client.command_block_screen.0.take() else {
            return;
        };
        // `EditBox.charTyped`: only the focused, editable box takes text.
        if !s.command.input.focused {
            self.client.command_block_screen.0 = Some(s);
            return;
        }
        let m = Measure(&self.client.gui.atlas.font);
        let c = Commands {
            dispatcher: super::chat::chat_tree(&self.client.remote),
            registries: &self.common.ui.registries,
        };
        s.command.type_text(&m, &c, &allowed);
        self.client.command_block_screen.0 = Some(s);
    }
    /// The edit screen's Done: a server's client sends the packet, the
    /// window's own world applies it (`handleSetCommandBlock`).
    pub(in crate::game::client_side) fn set_command_block(&mut self, s: &CommandBlockScreen) {
        if !self.common.can_use_game_master_blocks() {
            self.client_system_message(Text::translate("advMode.notAllowed", &[]));
            return;
        }
        if let Some(id) = s.cart {
            self.set_command_minecart(id, s);
            return;
        }
        let edit = CommandBlockEdit {
            pos: s.pos,
            command: s.command.value().to_owned(),
            track_output: s.track_output,
            mode: s.mode,
            conditional: s.conditional,
            auto: s.auto,
        };
        assert!(
            self.client.remote.is_some(),
            "set_command_block called without a server connection"
        );
        self.send(S::SetCommandBlock(play::SetCommandBlock {
            pos: [edit.pos.0, edit.pos.1, edit.pos.2],
            command: edit.command,
            mode: edit.mode.ordinal(),
            flags: i8::from(edit.track_output)
                | (i8::from(edit.conditional) << 1)
                | (i8::from(edit.auto) << 2),
        }));
    }
}

#[cfg(feature = "client")]
#[cfg(test)]
pub(in crate::game) mod tests {
    use super::*;

    /// The edit screen's boxes are re-made at the build's size and its
    /// buttons laid out once per build: a GUI scale change moves them with no
    /// draw, and a minecart's screen opening over a block's at the same size
    /// gets its own buttons. The rectangles are
    /// `AbstractCommandBlockEditScreen.init` and `addExtraControls` worked by
    /// hand for the test's 1280x720 window.
    #[test]
    #[ignore = "daily"]
    fn the_edit_screen_is_laid_out_by_the_build() {
        super::super::native_entity_refs::tests::with_client_game(|game| {
            game.client.title.0 = None;
            // 1280x720 at GUI scale 3 is 427x240.
            game.client.settings.gui_scale = 3;
            let block = CommandBlock::default;
            game.open_edit_screen((0, 0, 0), None, block(), Mode::Redstone, false);
            assert_eq!(game.client.screen, Screen::CommandBlock);
            game.build_screen();
            let boxes = |game: &crate::game::ClientGame<'_>| {
                let s = game.client.command_block_screen.0.as_ref().unwrap();
                let (i, p) = (&s.command.input, &s.previous);
                ([i.x, i.y, i.width, i.height], [p.x, p.y, p.width, p.height])
            };
            let buttons = |game: &crate::game::ClientGame<'_>, w, h| {
                game.built_command_block(w, h)
                    .map(|layout| layout.buttons.clone())
            };
            assert_eq!(boxes(game), ([63, 50, 300, 20], [63.0, 135.0, 276.0, 20.0]));
            assert_eq!(
                buttons(game, 427.0, 240.0),
                Some(vec![
                    (Button::Output, 343.0, 135.0, 20.0),
                    (Button::Mode, 59.0, 165.0, 100.0),
                    (Button::Conditional, 163.0, 165.0, 100.0),
                    (Button::Auto, 267.0, 165.0, 100.0),
                    (Button::Done, 59.0, 192.0, 150.0),
                    (Button::Cancel, 217.0, 192.0, 150.0),
                ])
            );
            // A minecart's screen at the same size: no mode switches, and the
            // output toggle lower.
            game.open_edit_screen((0, 0, 0), Some(7), block(), Mode::Redstone, false);
            game.build_screen();
            assert_eq!(
                buttons(game, 427.0, 240.0),
                Some(vec![
                    (Button::Output, 343.0, 150.0, 20.0),
                    (Button::Done, 59.0, 192.0, 150.0),
                    (Button::Cancel, 217.0, 192.0, 150.0),
                ])
            );
            // GUI scale 1 (1280x720): the build moves both boxes and the buttons.
            game.client.settings.gui_scale = 1;
            game.build_screen();
            assert_eq!(
                boxes(game),
                ([490, 50, 300, 20], [490.0, 150.0, 276.0, 20.0])
            );
            assert_eq!(
                buttons(game, 1280.0, 720.0),
                Some(vec![
                    (Button::Output, 770.0, 150.0, 20.0),
                    (Button::Done, 486.0, 312.0, 150.0),
                    (Button::Cancel, 644.0, 312.0, 150.0),
                ])
            );
        });
    }

    /// The event loop stub of the key-dispatch tests: no exit, no flow change.
    struct NoLoop;

    impl crate::game::event_loop::EventLoopCtl for NoLoop {
        fn exit(&self) {
            panic!("the command block focus test never exits the event loop");
        }

        fn set_control_flow(&self, _: winit::event_loop::ControlFlow) {}
    }

    /// The keyboard steps these tests press, through the screen's own key
    /// response (`Screen.keyPressed`): the suggestion precedence, the focus
    /// navigation, and the focused child's keys.
    fn press(game: &mut crate::game::ClientGame<'_>, key: KeyCode, shift: bool) {
        let modifiers = game.client.modifiers;
        game.client.modifiers = if shift {
            winit::keyboard::ModifiersState::SHIFT
        } else {
            winit::keyboard::ModifiersState::empty()
        };
        game.screen_key_response(&NoLoop, key, true, false, None)
            .expect("command block key dispatch");
        game.client.modifiers = modifiers;
    }

    /// One drawn frame at `size`, the size the screen is built at, so the
    /// targets the keyboard reaches are the ones it drew.
    fn draw(game: &mut crate::game::ClientGame<'_>, frame: &mut u64, size: [u32; 2]) {
        *frame += 1;
        sunrise_client::widgets::end_frame(*frame);
        game.build_screen_at(size);
        let _ = game.hud(size);
        *frame += 1;
        sunrise_client::widgets::end_frame(*frame);
    }

    /// A command block minecart's edit screen over the cart at `7`, with
    /// `block`'s data: the shared `AbstractCommandBlockEditScreen` both
    /// editors use, without needing a block in the world.
    fn open_cart(game: &mut crate::game::ClientGame<'_>, block: CommandBlock) {
        use sunrise_core::geometry::Vec3;
        use sunrise_gameplay_common::game::minecarts::{CartKind, Minecart};
        game.client.title.0 = None;
        game.client.settings.gui_scale = 1;
        // A game master opens the editor: its suggestions offer every command.
        game.common.creative = true;
        game.common.ui.registries.permission = 2;
        game.common
            .entities
            .carts
            .push(Minecart::new(7, CartKind::CommandBlock, Vec3::ZERO));
        game.open_edit_screen((0, 0, 0), Some(7), block, Mode::Redstone, false);
    }

    fn layout(
        game: &crate::game::ClientGame<'_>,
        size: [u32; 2],
    ) -> ([f32; 4], [f32; 4], Vec<(Button, f32, f32, f32)>) {
        let s = game
            .client
            .command_block_screen
            .0
            .as_ref()
            .expect("the edit screen is open");
        (
            s.command_rect(),
            s.previous(),
            CommandBlockScreen::buttons(size[0] as f32, size[1] as f32, true),
        )
    }

    fn command_value(game: &crate::game::ClientGame<'_>) -> String {
        game.client
            .command_block_screen
            .0
            .as_ref()
            .expect("the edit screen is open")
            .command
            .value()
            .to_owned()
    }

    fn suggestion(game: &crate::game::ClientGame<'_>) -> Option<String> {
        game.client
            .command_block_screen
            .0
            .as_ref()
            .expect("the edit screen is open")
            .command
            .input
            .suggestion
            .clone()
    }

    fn suggestions_visible(game: &crate::game::ClientGame<'_>) -> bool {
        game.client
            .command_block_screen
            .0
            .as_ref()
            .expect("the edit screen is open")
            .command
            .suggestions_visible()
    }

    /// `AbstractCommandBlockEditScreen.setInitialFocus` and `addWidget`:
    /// the command box, the previous output box, then the buttons, and Tab
    /// on the closed suggestion list (`allowHiding`) moves the focus there.
    #[test]
    #[ignore = "daily"]
    fn command_block_tab_walks_the_command_box_previous_output_and_buttons() {
        super::super::native_entity_refs::tests::with_client_game(|game| {
            // A previous output shows the read-only box in the tab order.
            let block = CommandBlock {
                track_output: false,
                ..CommandBlock::default()
            };
            open_cart(game, block);
            let size = [1280, 720];
            let mut frame = 0;
            draw(game, &mut frame, size);
            let (command, previous, buttons) = layout(game, size);
            // The command box opens with the full command list showing
            // (`CommandSuggestions.updateCommandInfo` on an empty box).
            // Escape hides it; a hidden list leaves Tab to the screen.
            press(game, KeyCode::Escape, false);
            assert_eq!(game.client.screen, Screen::CommandBlock);
            draw(game, &mut frame, size);

            // The first Tab starts the keyboard's focus where vanilla's
            // `setInitialFocus` put it: the command box.
            press(game, KeyCode::Tab, false);
            assert_eq!(game.screen_focus_rect(), Some(command));
            assert!(
                game.client
                    .command_block_screen
                    .0
                    .as_ref()
                    .unwrap()
                    .command
                    .input
                    .focused
            );

            // Then Tab follows `AbstractCommandBlockEditScreen.init`'s child
            // order: previous output, Output, Done, Cancel, and back round.
            let mut order = vec![previous];
            order.extend(buttons.iter().map(|(_, x, y, w)| [*x, *y, *w, 20.0]));
            order.push(command);
            for rect in order {
                press(game, KeyCode::Tab, false);
                assert_eq!(
                    game.screen_focus_rect(),
                    Some(rect),
                    "Tab advances to the next child of the edit screen"
                );
            }

            // Shift+Tab steps back the same way: from the box it wraps to
            // the last button.
            let (_, _, buttons) = layout(game, size);
            let (_, x, y, w) = *buttons.last().unwrap();
            press(game, KeyCode::Tab, true);
            assert_eq!(game.screen_focus_rect(), Some([x, y, w, 20.0]));
            press(game, KeyCode::Tab, true);
            let (_, x, y, w) = buttons[buttons.len() - 2];
            assert_eq!(game.screen_focus_rect(), Some([x, y, w, 20.0]));
        });
    }

    /// `CommandSuggestions.keyPressed` runs before `Screen.keyPressed`: an
    /// open list takes Tab, Shift+Tab, Up, Down and Escape; once hidden,
    /// Tab is the screen's and moves the focus.
    #[test]
    #[ignore = "daily"]
    fn command_block_open_suggestions_take_tab_and_arrows_before_focus_navigation() {
        super::super::native_entity_refs::tests::with_client_game(|game| {
            open_cart(game, CommandBlock::default());
            let size = [1280, 720];
            let mut frame = 0;
            draw(game, &mut frame, size);
            let (command, _, buttons) = layout(game, size);
            // The box opens with the full command list showing; Escape hides
            // it so focus navigation starts from the box.
            press(game, KeyCode::Escape, false);
            draw(game, &mut frame, size);
            assert!(!suggestions_visible(game));
            press(game, KeyCode::Tab, false);
            assert_eq!(game.screen_focus_rect(), Some(command));

            // Typing a command's first letter shows its completions.
            game.screen_chars_typed(Some("g"));
            assert_eq!(command_value(game), "g");
            assert!(suggestions_visible(game), "the completions are showing");
            let ghost = suggestion(game);
            assert!(ghost.is_some(), "the first completion is previewed");

            // Tab fills the highlighted suggestion and leaves the focus on
            // the box (`allowHiding` makes a closed list decline Tab).
            press(game, KeyCode::Tab, false);
            let filled = command_value(game);
            assert_ne!(filled, "g", "Tab filled a completion");
            assert!(filled.starts_with('g'));
            assert_eq!(game.screen_focus_rect(), Some(command));
            assert!(suggestions_visible(game));

            // Shift+Tab cycles the list, still without moving the focus.
            press(game, KeyCode::Tab, true);
            assert_eq!(game.screen_focus_rect(), Some(command));

            // Up and Down move the highlighted completion, not the focus or
            // the text.
            let before = command_value(game);
            let ghost = suggestion(game);
            press(game, KeyCode::ArrowDown, false);
            assert_ne!(suggestion(game), ghost, "Down moved the highlight");
            assert_eq!(command_value(game), before);
            assert_eq!(game.screen_focus_rect(), Some(command));
            press(game, KeyCode::ArrowUp, false);
            assert_eq!(suggestion(game), ghost, "Up came back");
            assert_eq!(command_value(game), before);
            assert_eq!(game.screen_focus_rect(), Some(command));

            // Escape hides the list and leaves the screen open.
            press(game, KeyCode::Escape, false);
            assert!(!suggestions_visible(game));
            assert_eq!(game.client.screen, Screen::CommandBlock);
            // The next frame draws no suggestion rows to focus.
            draw(game, &mut frame, size);

            // With the list hidden, Tab is the screen's: it moves the focus
            // off the command box to the first button.
            let (_, first_x, first_y, first_w) = buttons[0];
            press(game, KeyCode::Tab, false);
            assert_eq!(
                game.screen_focus_rect(),
                Some([first_x, first_y, first_w, 20.0]),
                "a closed list leaves Tab to `Screen.keyPressed`"
            );
        });
    }

    /// `Screen.setFocused`: a focused button blurs the edit box, so typed
    /// text does not edit the command, and Enter or Space presses the button
    /// before the edit screen's Enter-for-Done fallback.
    #[test]
    #[ignore = "daily"]
    fn command_block_focused_cancel_blurs_the_box_and_closes_without_the_edit() {
        super::super::native_entity_refs::tests::with_client_game(|game| {
            // Allowed to edit, with no connection: a Done would reach the
            // packet send and panic, so a passing Cancel proves no edit was
            // sent.
            game.common.creative = true;
            game.common.ui.registries.permission = 2;
            let size = [854, 480];
            for key in [KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space] {
                open_cart(game, CommandBlock::default());
                let mut frame = 0;
                draw(game, &mut frame, size);
                // The box opens with the command list showing: hide it so the
                // keyboard focus starts from the box.
                press(game, KeyCode::Escape, false);
                draw(game, &mut frame, size);
                let (_, _, buttons) = layout(game, size);
                let (_, x, y, w) = *buttons.iter().find(|(b, ..)| *b == Button::Cancel).unwrap();
                let cancel = [x, y, w, 20.0];
                // Tab from the command box to Cancel through Done.
                press(game, KeyCode::Tab, false);
                for _ in 0..buttons.len() {
                    if game.screen_focus_rect() == Some(cancel) {
                        break;
                    }
                    press(game, KeyCode::Tab, false);
                }
                assert_eq!(game.screen_focus_rect(), Some(cancel));

                // The command box let go of the focus: typed text is not an
                // edit of the command.
                let s = game.client.command_block_screen.0.as_ref().unwrap();
                assert!(!s.command.input.focused, "a focused button blurs the box");
                assert!(!s.previous.focused);
                let before = command_value(game);
                game.screen_chars_typed(Some("z"));
                assert_eq!(command_value(game), before);
                assert!(!game.command_block_field_focused());

                // Enter/Space press the focused Cancel: the editor closes
                // without sending the edit.
                press(game, key, false);
                assert_eq!(game.client.screen, Screen::Playing);
                assert!(game.client.command_block_screen.0.is_none());
                let cart = game
                    .common
                    .entities
                    .carts
                    .iter()
                    .find(|c| c.core.id == 7)
                    .expect("the edited cart");
                assert_eq!(cart.command.command, before);
            }
        });
    }

    /// A dialog over the editor is the frontmost screen: its Tab and arrow
    /// navigation is not taken by the editor's open suggestion list.
    #[test]
    #[ignore = "daily"]
    fn dialog_over_the_command_editor_keeps_tab_and_arrows_from_its_suggestions() {
        super::super::native_entity_refs::tests::with_client_game(|game| {
            open_cart(game, CommandBlock::default());
            let size = [1280, 720];
            let mut frame = 0;
            draw(game, &mut frame, size);
            // The box opens with the command list showing; hide it so the
            // typed letter shows its own completions.
            press(game, KeyCode::Escape, false);
            draw(game, &mut frame, size);
            game.screen_chars_typed(Some("g"));
            assert!(suggestions_visible(game));
            let value = command_value(game);
            let ghost = suggestion(game);

            let dialog = sunrise_command::snbt::parse_fully(
                r#"{type:"minecraft:notice",title:"N",inputs:[{type:"minecraft:text",key:"a",label:"A"},{type:"minecraft:text",key:"b",label:"B"}],action:{label:"Done"}}"#,
            )
            .expect("the dialog parses");
            game.show_dialog(&dialog);
            draw(game, &mut frame, size);
            assert!(game.dialog_open());

            // Tab navigates the dialog: the focus lands on one of its
            // controls, and the suggestion it would otherwise have filled
            // stays as it was.
            let order = game
                .dialog_navigation_order()
                .expect("the dialog's controls");
            press(game, KeyCode::Tab, false);
            let focus = game.screen_focus_rect().expect("Tab focused the dialog");
            assert!(
                order.contains(&focus),
                "Tab focused a dialog control, not the editor behind it"
            );
            assert_eq!(command_value(game), value);
            assert_eq!(suggestion(game), ghost);

            // An arrow steps within the dialog too, and the open list keeps
            // its highlighted completion.
            press(game, KeyCode::ArrowDown, false);
            let moved = game
                .screen_focus_rect()
                .expect("Down focused a dialog control");
            assert_ne!(moved, focus, "Down stepped to the next dialog control");
            assert!(order.contains(&moved), "the arrow stayed in the dialog");
            assert_eq!(suggestion(game), ghost);
            assert_eq!(command_value(game), value);

            // Escape closes the dialog rather than hiding the editor's list.
            press(game, KeyCode::Escape, false);
            assert!(!game.dialog_open());
            assert!(suggestions_visible(game));
        });
    }
}
