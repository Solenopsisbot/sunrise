use super::*;
use sunrise_items::creative_catalog::{item_group_key, mod_item_group_key};

fn creative_scrollbar_cursor(
    over: bool,
    can_scroll: bool,
    scrolling: bool,
) -> Option<sunrise_client::widgets::Cursor> {
    use sunrise_client::widgets::Cursor;
    over.then_some(if !can_scroll {
        Cursor::NotAllowed
    } else if scrolling {
        Cursor::ResizeNs
    } else {
        Cursor::PointingHand
    })
}

impl crate::game::ClientGame<'_> {
    pub(in crate::game) fn creative_origin(batch: &HudBatch) -> (f32, f32) {
        Self::creative_origin_in(batch.size())
    }

    #[inline(always)]
    pub(in crate::game) fn creative_origin_in(gui: (f32, f32)) -> (f32, f32) {
        sunrise_client::window::centered_gui_origin(gui, Creative::WIDTH, Creative::HEIGHT)
    }

    /// Directly activate a creative screen widget (page buttons or search box) by its bound
    /// native action tag without coordinate re-hit-testing.
    pub(in crate::game) fn creative_press_child(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        tag: u64,
        right: bool,
        mapped_cursor: (f32, f32),
        original_rect: [f32; 4],
    ) -> bool {
        match tag {
            1 | 2 => {
                if right {
                    return false;
                }
                let turned = self.turn_creative_page(if tag == 1 { -1 } else { 1 });
                if turned {
                    self.play_audio_button_click(lp);
                }
                turned
            }
            3 => {
                if right || !self.client.creative_screen.0.tab().search {
                    return false;
                }
                let shift = self.has_shift_down();
                let search = &mut self.client.creative_screen.0.search;
                search.x = original_rect[0];
                search.y = original_rect[1];
                search.width = original_rect[2];
                search.click(&self.client.gui.atlas, mapped_cursor.0, shift, false);
                true
            }
            _ => false,
        }
    }

    /// Turns the tabs' page back (-1) or on (1), if there is one there. Whether it did.
    pub(in crate::game::client_side) fn turn_creative_page(&mut self, step: i32) -> bool {
        let turned = self.client.creative_screen.0.turn_page(step);
        if turned {
            self.refresh_saved_hotbars();
        }
        turned
    }

    pub(in crate::game) fn click_creative(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        right: bool,
    ) -> bool {
        if self.mod_browser_press(lp, right) {
            return true;
        }
        let Some(size) = self
            .client
            .renderer
            .0
            .as_ref()
            .map(|r| [r.config.width, r.config.height])
        else {
            return false;
        };
        let frame = self.gui_frame_for(size);
        let (ox, oy) = Self::creative_origin_in(frame.size());
        let (cx, cy) = self.client.cursor;
        if !sunrise_client::widgets::is_blocking_engine_widget_click()
            && self.client.creative_screen.0.has_page_arrows()
            && let Some(step) = creative_page_arrow((ox, oy), (cx, cy))
        {
            // The arrow took the press, so its release is not the container's.
            self.client.inv_clicks.skip_release();
            if !right && self.turn_creative_page(step) {
                self.play_audio_button_click(lp);
            }
            return true;
        }
        // Only the clicked tab's index is needed: cloning the tabs here copied
        // every tab's items on each click, saved hotbars' stacks included.
        let creative = &self.client.creative_screen.0;
        let clicked = creative.tabs.iter().position(|t| {
            let (tx, ty) = Creative::tab_position(t);
            creative.on_page(t)
                && cx >= ox + tx
                && cx < ox + tx + 26.0
                && cy >= oy + ty
                && cy < oy + ty + 32.0
        });
        if let Some(i) = clicked {
            select_creative_tab(
                &mut self.client.creative_screen.0,
                &mut self.client.inv_clicks,
                i,
            );
            self.build_screen(lp);
            self.refresh_saved_hotbars();
            self.client.inv_drag = None;
            self.client.last_inv_click = None;
            return true;
        }
        if self.creative_inventory_open() {
            if Self::creative_trash_hovered_in(frame.size(), self.client.cursor) {
                if self.has_shift_down() {
                    lp.common.pl.inventory.fill(None);
                    lp.common.pl.armor.fill(None);
                    lp.common.pl.offhand = None;
                    lp.common.pl.equipment = Default::default();
                    lp.common.pl.craft_grid[..4].fill(None);
                    self.apply_equipment(lp);
                    if self.client.remote.is_some() {
                        self.send_creative_slots(lp);
                    }
                } else {
                    lp.common.pl.carried = None;
                }
                self.client.inv_drag = None;
                self.client.inv_clicks = Default::default();
                return true;
            } else if self.slot_at_in(lp, frame.size(), cx, cy).is_some()
                || self.clicked_outside_in(lp, frame.size())
            {
                return self.inventory_press(lp, right);
            }
            return false;
        }
        if !right
            && !sunrise_client::widgets::is_blocking_engine_widget_click()
            && self.creative_search_click(ox, oy)
        {
            return true;
        }
        if self.is_redirecting_engine_click() {
            return false;
        }
        // Holding the scrollbar scrolls as the mouse moves (mouseDragged).
        if !right
            && self.client.creative_screen.0.press_scrollbar(
                cx - ox,
                cy - oy,
                &self.common.pack.names,
            )
        {
            return true;
        }
        if self.slot_at_in(lp, frame.size(), cx, cy).is_some()
            || self.clicked_outside_in(lp, frame.size())
        {
            return self.inventory_press(lp, right);
        }
        false
    }
    /// The stack at a resolved display slot on the active item tab, accounting for scroll.
    pub fn creative_display_stack(&self, slot: usize) -> Option<ItemStack> {
        let shown = self
            .client
            .creative_screen
            .0
            .display_window(&self.common.pack.names);
        shown.stack(slot).cloned()
    }
    pub fn creative_inventory_open(&self) -> bool {
        self.client.screen == Screen::Creative && self.client.creative_screen.0.tab().inventory
    }
    /// A click on the search tab's box (`EditBox.onClick`).
    pub(in crate::game::client_side) fn creative_search_click(&mut self, ox: f32, oy: f32) -> bool {
        if !self.client.creative_screen.0.tab().search {
            return false;
        }
        let (x, y, w, h) = (ox + 82.0, oy + 6.0, 80.0, 9.0);
        let (mx, my) = self.client.cursor;
        if mx < x || my < y || mx >= x + w || my >= y + h {
            return false;
        }
        let shift = self.has_shift_down();
        let search = &mut self.client.creative_screen.0.search;
        search.x = x;
        search.y = y;
        search.width = w;
        search.click(&self.client.gui.atlas, mx, shift, false);
        true
    }
    /// An item tab of the creative screen (its ItemPickerMenu).
    pub fn creative_tab_open(&self) -> bool {
        self.client.screen == Screen::Creative && !self.client.creative_screen.0.tab().inventory
    }
    /// A creative tab's title: `itemGroup.*` for vanilla's; a mod tab's
    /// `itemGroup.<mod>.<name>`, else its `title` as a lang key (a mod's own
    /// `itemGroup.<mod>`), else `title` as English text.
    pub(in crate::game::client_side) fn creative_tab_title(
        &self,
        tab: &sunrise_client::creative::Tab,
    ) -> String {
        if let Some((name, _, translate)) = &tab.name {
            return if *translate {
                self.common.translate(name).unwrap_or_else(|| name.clone())
            } else {
                name.clone()
            };
        }
        match item_group_key(&tab.id) {
            Some(key) => self.translate_with_fallback(key, &tab.title),
            None => {
                let own = self.translate_with_fallback(&tab.title, &tab.title);
                self.translate_with_fallback(&mod_item_group_key(&tab.id), &own)
            }
        }
    }
    /// `CreativeModeInventoryScreen.getTooltipFromContainerItem`: the lines
    /// that follow the item's name, none for a category tab's own grid slots
    /// (`grid`): the names of the tabs containing the stack, in blue, then on
    /// the search tab's grid the tags a `#` search shows, in dark purple.
    pub(in crate::game::client_side) fn creative_tooltip_tabs(
        &self,
        stack: &ItemStack,
        grid: bool,
    ) -> Vec<(sunrise_game_data::text::Text, u32)> {
        let screen = &self.client.creative_screen.0;
        let tab = screen.tab();
        let category = !tab.search && !tab.inventory;
        if !sunrise_client::creative::tooltip_lists_tabs(category, grid) {
            return Vec::new();
        }
        let blue = rgba(85, 85, 255, 255);
        let dark_purple = rgba(170, 0, 170, 255);
        let mut lines: Vec<(sunrise_game_data::text::Text, u32)> = screen
            .tabs_containing(stack)
            .into_iter()
            .map(|i| {
                let title = self.creative_tab_title(&screen.tabs[i]);
                (sunrise_game_data::text::Text::literal(title), blue)
            })
            .collect();
        if tab.search && grid {
            for tag in screen.search_tag_lines(stack) {
                lines.push((sunrise_game_data::text::Text::literal(tag), dark_purple));
            }
        }
        lines
    }
    pub(in crate::game::client_side) fn creative_trash_hovered(
        batch: &HudBatch,
        cursor: (f32, f32),
    ) -> bool {
        Self::creative_trash_hovered_in(batch.size(), cursor)
    }

    #[inline(always)]
    pub(in crate::game::client_side) fn creative_trash_hovered_in(
        gui: (f32, f32),
        cursor: (f32, f32),
    ) -> bool {
        let (ox, oy) = Self::creative_origin_in(gui);
        let (x, y) = Creative::TRASH_POSITION;
        cursor.0 >= ox + x
            && cursor.0 < ox + x + 16.0
            && cursor.1 >= oy + y
            && cursor.1 < oy + y + 16.0
    }
    /// `CreativeModeInventoryScreen.extractRenderState`: item slots share the
    /// container screen's hover target for their highlight and tooltip. False if no tab was drawn.
    pub(in crate::game) fn draw_creative(
        &mut self,
        lp: &mut crate::game::ClientTurn,
        batch: &mut HudBatch,
    ) -> bool {
        // CreativeModeInventoryScreen: `CommonComponents.EMPTY` for a title.
        screen_info::begin_container("creative");
        let (ox, oy) = Self::creative_origin(batch);
        let selected = self.client.creative_screen.0.selected_index();
        // Only what is drawn of the tabs: their stacks stay where they are.
        let tabs = self.client.creative_screen.0.tab_headers();
        let Some(tab) = tabs.get(selected.min(tabs.len().saturating_sub(1))) else {
            return false;
        };
        let tab_sprite = |t: &sunrise_client::creative::Tab, on: bool| {
            format!(
                "container/creative_inventory/tab_{}_{}_{}",
                if t.top { "top" } else { "bottom" },
                if on { "selected" } else { "unselected" },
                t.column + 1
            )
        };
        self.render_transparent_background(lp, "creative", batch);
        // Unselected tabs behind the panel, then the panel, then the selected tab.
        for (i, t) in tabs.iter().enumerate() {
            if i != selected && self.client.creative_screen.0.on_page(t) {
                let (tx, ty) = Creative::tab_position(t);
                sunrise_client::ui::nine_slice(
                    batch,
                    &self.client.gui.atlas,
                    &tab_sprite(t, false),
                    ox + tx,
                    oy + ty,
                    26.0,
                    32.0,
                    u32::MAX,
                );
                let mouse = (self.client.cursor.0 - ox, self.client.cursor.1 - oy);
                if Creative::tab_wants_hand(t, false, mouse) {
                    sunrise_client::widgets::request_cursor(
                        sunrise_client::widgets::Cursor::PointingHand,
                    );
                }
            }
        }
        let background = if tab.search {
            "gui/container/creative_inventory/tab_item_search"
        } else if tab.inventory {
            "gui/container/creative_inventory/tab_inventory"
        } else {
            "gui/container/creative_inventory/tab_items"
        };
        batch.sprite_region(
            &self.client.gui.atlas,
            background,
            [ox, oy, Creative::WIDTH, Creative::HEIGHT],
            256.0,
            256.0,
        );
        let (tx, ty) = Creative::tab_position(tab);
        sunrise_client::ui::nine_slice(
            batch,
            &self.client.gui.atlas,
            &tab_sprite(tab, true),
            ox + tx,
            oy + ty,
            26.0,
            32.0,
            u32::MAX,
        );
        self.draw_screen_phase(
            lp,
            batch,
            sunrise_client::screen_draw::RenderPhase::Background,
        );
        for t in tabs
            .iter()
            .filter(|t| self.client.creative_screen.0.on_page(t))
        {
            let (tx, ty) = Creative::tab_position(t);
            let stack = ItemStack {
                item: Arc::from(t.icon.as_str()),
                count: 1,
                damage: 0,
                extra: None,
            };
            self.draw_item(
                lp,
                batch,
                &stack,
                ox + tx + 5.0,
                oy + ty + if t.top { 9.0 } else { 7.0 },
            );
        }
        let atlas = &self.client.gui.atlas;
        if !tab.inventory {
            let title = self.creative_tab_title(tab);
            batch.text(
                atlas,
                &title,
                ox + 8.0,
                oy + 6.0,
                tab.name
                    .as_ref()
                    .and_then(|n| n.1)
                    .map_or(rgba(64, 64, 64, 255), |c| {
                        rgba((c >> 16) as u8, (c >> 8) as u8, c as u8, 255)
                    }),
                false,
            );
        }
        if tab.search {
            // CreativeModeInventoryScreen: an unbordered EditBox of 50 at (82, 6).
            if sunrise_client::widgets::is_collecting_widgets() {
                let mut search = self.client.creative_screen.0.search.clone();
                search.x = ox + 82.0;
                search.y = oy + 6.0;
                search.width = 80.0;
                search.bordered = false;
                search.focused = true;
                search.text_color = u32::MAX;
                search.max_length = clipboard::CREATIVE_SEARCH_CHARS;
                sunrise_client::widgets::with_native_action(3, || {
                    search.draw(batch, atlas, None);
                });
            } else {
                let search = &mut self.client.creative_screen.0.search;
                search.x = ox + 82.0;
                search.y = oy + 6.0;
                search.width = 80.0;
                search.bordered = false;
                search.focused = true;
                search.text_color = u32::MAX;
                search.max_length = clipboard::CREATIVE_SEARCH_CHARS;
                if sunrise_client::widgets::narrating() {
                    search.message = screen_info::tr("itemGroup.search", &[]);
                }
                sunrise_client::widgets::with_native_action(3, || {
                    search.draw(batch, atlas, None);
                });
            }
        }
        // The hovered stack, and whether it is a grid slot (`CustomCreativeSlot`).
        let mut hovered: Option<(ItemStack, bool)> = None;
        // Use the same padded slot bounds as clicks and the other menus, so
        // highlights and tooltips remain visible between adjacent items.
        let hovered_slot = self.slot_at(lp, batch, self.client.cursor.0, self.client.cursor.1);
        if tab.inventory {
            self.draw_player_preview(
                lp,
                batch,
                ox + 73.0,
                oy + 6.0,
                ox + 105.0,
                oy + 49.0,
                20.0,
                0.0625,
            );
            let trash = Self::creative_trash_hovered(batch, self.client.cursor);
            let (tx, ty) = Creative::TRASH_POSITION;
            if trash {
                self.draw_slot_highlight(batch, false, ox + tx, oy + ty);
            }
            self.draw_hovered_slot_highlight(lp, batch, false, ox, oy);
            self.draw_inventory_slots(lp, batch, ox, oy);
            if trash {
                self.draw_slot_highlight(batch, true, ox + tx, oy + ty);
            }
            self.draw_hovered_slot_highlight(lp, batch, true, ox, oy);
        } else {
            let shown = self
                .client
                .creative_screen
                .0
                .display_window(&self.common.pack.names);
            for (slot, (x, y)) in Creative::display_slots() {
                let Some(stack) = shown.stack(slot) else {
                    continue;
                };
                let (x, y) = (ox + x, oy + y);
                let over = hovered_slot == Some(slot);
                if over {
                    self.draw_slot_highlight(batch, false, x, y);
                }
                self.draw_item(lp, batch, stack, x, y);
                if over {
                    self.draw_slot_highlight(batch, true, x, y);
                    hovered = Some((stack.clone(), true));
                }
            }
            let drag = self.drag_view(lp);
            for c in 0..9 {
                let (x, y) = (ox + 9.0 + c as f32 * 18.0, oy + 112.0);
                let over = hovered_slot == Some(c);
                if over {
                    self.draw_slot_highlight(batch, false, x, y);
                }
                let stack = lp.common.pl.inventory[c].clone();
                self.draw_slot_item(lp, batch, drag.as_ref(), c, &stack, x, y);
                if over {
                    self.draw_slot_highlight(batch, true, x, y);
                    hovered = lp.common.pl.inventory[c].clone().map(|s| (s, false));
                }
            }
            let scroller = if shown.can_scroll() {
                "container/creative_inventory/scroller"
            } else {
                "container/creative_inventory/scroller_disabled"
            };
            sunrise_client::ui::nine_slice(
                batch,
                &self.client.gui.atlas,
                scroller,
                ox + Creative::SCROLL_X,
                oy + Creative::SCROLL_Y + self.client.creative_screen.0.scroller_offset(),
                12.0,
                15.0,
                u32::MAX,
            );
            let creative = &self.client.creative_screen.0;
            let local_cursor = (self.client.cursor.0 - ox, self.client.cursor.1 - oy);
            if let Some(cursor) = creative_scrollbar_cursor(
                creative.inside_scrollbar(local_cursor.0, local_cursor.1),
                shown.can_scroll(),
                creative.scrolling,
            ) {
                sunrise_client::widgets::request_cursor(cursor);
            }
        }
        let effect_tip = self.draw_inventory_effects(lp, batch, (ox, oy), Creative::WIDTH as i32);
        let arrows = self.client.creative_screen.0.has_page_arrows();
        if arrows {
            draw_creative_page_arrows(
                batch,
                &self.client.gui.atlas,
                (ox, oy),
                self.client.cursor,
                &self.client.creative_screen.0,
            );
        }
        let browser_tip = self.draw_mod_browser(lp, batch);
        self.draw_screen_phase(
            lp,
            batch,
            sunrise_client::screen_draw::RenderPhase::Foreground,
        );
        self.draw_carried(lp, batch);
        if tab.inventory {
            if Self::creative_trash_hovered(batch, self.client.cursor) {
                // `CreativeModeInventoryScreen`: the destroy slot's tooltip is
                // `inventory.binSlot`, not an English literal.
                let destroy = self.translate_with_fallback("inventory.binSlot", "Destroy Item");
                self.tooltip(
                    lp,
                    batch,
                    &destroy,
                    self.client.cursor.0,
                    self.client.cursor.1,
                );
            } else if let Some(slot) =
                self.slot_at(lp, batch, self.client.cursor.0, self.client.cursor.1)
                && let Some(stack) = self.slot_view(lp, slot)
                && self.tooltip_with_carried(lp, &stack)
            {
                let tabs = self.creative_tooltip_tabs(&stack, false);
                self.draw_stack_tooltip_with(
                    lp,
                    batch,
                    &stack,
                    false,
                    self.client.cursor.0,
                    self.client.cursor.1,
                    tabs,
                );
            }
        } else if let Some((item, grid)) = hovered
            && self.tooltip_with_carried(lp, &item)
        {
            let tabs = self.creative_tooltip_tabs(&item, grid);
            // A `CustomCreativeSlot`: TooltipFlag.asCreative.
            self.draw_stack_tooltip_with(
                lp,
                batch,
                &item,
                grid,
                self.client.cursor.0,
                self.client.cursor.1,
                tabs,
            );
        }
        if let Some(lines) = effect_tip {
            self.draw_tooltip_lines(
                lp,
                batch,
                &lines,
                self.client.cursor.0,
                self.client.cursor.1,
            );
        }
        // CreativeModeInventoryScreen.checkTabHovering: a tab says its name.
        if let Some(i) = self
            .client
            .creative_screen
            .0
            .hovered_tab((ox, oy), self.client.cursor)
            && let Some(t) = tabs.get(i)
        {
            let title = self.creative_tab_title(t);
            self.tooltip(
                lp,
                batch,
                &title,
                self.client.cursor.0,
                self.client.cursor.1,
            );
        }
        if arrows && creative_page_arrow((ox, oy), self.client.cursor).is_some() {
            let (x, y) = self.client.cursor;
            let page = creative_page_tooltip(&self.client.creative_screen.0);
            self.draw_tooltip_lines(lp, batch, &[(page, u32::MAX)], x, y);
        }
        if let Some(tooltip) = browser_tip {
            self.draw_mod_browser_tooltip(lp, batch, tooltip);
        }
        true
    }
    /// Vanilla tooltip: dark box with a purple gradient border, laid out and
    /// drawn like an item tooltip (4 px of padding on every side).
    pub(in crate::game) fn tooltip(
        &self,
        lp: &mut crate::game::ClientTurn,
        batch: &mut HudBatch,
        text: &str,
        x: f32,
        y: f32,
    ) {
        self.draw_tooltip_lines(
            lp,
            batch,
            &[(sunrise_game_data::text::Text::literal(text), u32::MAX)],
            x,
            y,
        );
    }
}

/// The page arrows' rectangles, back then on: Fabric's, in the window's top right corner.
fn creative_page_arrows((ox, oy): (f32, f32)) -> [(i32, [f32; 4]); 2] {
    [(-1, 171.0), (1, 181.0)].map(|(step, x)| (step, [ox + x, oy + 4.0, 10.0, 12.0]))
}

/// The step of the page arrow at `cursor`.
fn creative_page_arrow(origin: (f32, f32), cursor: (f32, f32)) -> Option<i32> {
    creative_page_arrows(origin)
        .into_iter()
        .find(|(_, [x, y, w, h])| {
            (*x..x + w).contains(&cursor.0) && (*y..y + h).contains(&cursor.1)
        })
        .map(|(step, _)| step)
}

/// Fabric's tooltip over either arrow, "Page 1/2".
fn creative_page_tooltip(creative: &Creative) -> sunrise_game_data::text::Text {
    sunrise_game_data::text::Text::tr(
        "fabric.gui.creativeTabPage",
        &[&(creative.page + 1), &creative.pages()],
    )
}

fn draw_creative_page_arrows(
    batch: &mut HudBatch,
    atlas: &sunrise_client::hud::HudAtlas,
    origin: (f32, f32),
    cursor: (f32, f32),
    creative: &Creative,
) {
    use mod_api::client::widgets::ButtonSprites;
    use sunrise_client::ui::{ButtonStyle, ButtonVisualState, button_decorated};
    let hovered = creative_page_arrow(origin, cursor);
    for (step, rect) in creative_page_arrows(origin) {
        let (tag, label, name, active) = if step < 0 {
            (1, "<", "previous", creative.page > 0)
        } else {
            (2, ">", "next", creative.page + 1 < creative.pages())
        };
        let normal = format!("sunrise:gui/creative_page_{name}");
        let mut sprites = ButtonSprites::new(normal.clone());
        sprites.highlighted = Some(format!("{normal}_highlighted"));
        sprites.disabled = Some(format!("{normal}_disabled"));
        let label = sunrise_game_data::text::Text::literal(label);
        sunrise_client::widgets::with_native_action(tag, || {
            button_decorated(
                batch,
                atlas,
                rect,
                &label,
                ButtonVisualState {
                    active,
                    hovered: hovered == Some(step),
                    focused: false,
                },
                // The art is the arrow: the label is only narrated.
                ButtonStyle {
                    sprites: Some(&sprites),
                    label_text_color: Some(0),
                    ..ButtonStyle::default()
                },
                |rect| sunrise_client::widgets::Narratable::button(label.plain(), rect, active),
            );
        });
    }
}

use sunrise_gameplay_common::game::held_items::HeldItemsGameExt1 as _;

#[cfg(test)]
mod page_arrow_tests {
    use super::*;
    use sunrise_client::{
        hud::{GuiSprite, HudAtlas, Rect},
        widgets::{self, Cursor, ScreenInfo},
    };
    use sunrise_game_data::lang::{Language, scoped};

    /// Two pages, `page` shown.
    fn creative(page: u32) -> Creative {
        let tab = |id: &str, page: u32| {
            serde_json::json!({"id": id, "type": "CATEGORY", "row": "TOP", "column": 0,
                "page": page, "title": "", "build": []})
        };
        let mut creative = Creative::from_json(&serde_json::json!({
            "schema": 4, "item_features": {}, "potion_features": {},
            "tabs": [tab("test:a", 0), tab("test:b", 1)],
        }))
        .unwrap();
        creative.set_page(page);
        creative
    }

    #[test]
    fn creative_scrollbar_cursor_tracks_hover_and_drag() {
        assert_eq!(
            creative_scrollbar_cursor(true, true, false),
            Some(Cursor::PointingHand)
        );
        assert_eq!(
            creative_scrollbar_cursor(true, true, true),
            Some(Cursor::ResizeNs)
        );
        assert_eq!(creative_scrollbar_cursor(false, true, false), None);
        assert_eq!(
            creative_scrollbar_cursor(true, false, false),
            Some(Cursor::NotAllowed)
        );
        assert_eq!(creative_scrollbar_cursor(false, false, false), None);
    }

    #[test]
    fn page_arrows_sit_inside_the_window() {
        let origin = (100.0, 50.0);
        assert_eq!(
            creative_page_arrows(origin),
            [
                (-1, [271.0, 54.0, 10.0, 12.0]),
                (1, [281.0, 54.0, 10.0, 12.0])
            ]
        );
        for (cursor, step) in [
            ((271.0, 54.0), Some(-1)),
            ((280.9, 65.9), Some(-1)),
            ((281.0, 54.0), Some(1)),
            ((290.9, 65.9), Some(1)),
            ((270.9, 60.0), None),
            ((291.0, 60.0), None),
            ((275.0, 53.9), None),
            ((275.0, 66.0), None),
        ] {
            assert_eq!(creative_page_arrow(origin, cursor), step, "{cursor:?}");
        }
    }

    /// The arrow named `name` of `atlas`.
    fn arrow_rect(atlas: &HudAtlas, name: &str) -> Rect {
        let id = format!("sunrise:gui/creative_page_{name}");
        let Some(GuiSprite::Present { rect, .. }) = atlas.gui_lookup(&id) else {
            panic!("no {id}")
        };
        assert_eq!((rect.w, rect.h), (10, 12), "{id}");
        rect
    }

    /// The `w x h` texels of `atlas` that `rect` covers.
    fn texels(atlas: &HudAtlas, rect: Rect, (w, h): (u32, u32)) -> Vec<[u8; 4]> {
        let texel = |u: f32, v: f32| {
            let (x, y) = (u * atlas.width as f32, v * atlas.height as f32);
            (x.round() as u32, y.round() as u32)
        };
        let (x0, y0) = texel(rect.u0, rect.v0);
        assert_eq!(texel(rect.u1, rect.v1), (x0 + w, y0 + h));
        (0..w * h)
            .map(|i| {
                let at = ((y0 + i / w) * atlas.width + x0 + i % w) as usize * 4;
                atlas.pixels[at..at + 4].try_into().unwrap()
            })
            .collect()
    }

    /// The texel at `x, y` of the test sheet: its own coordinates.
    fn sheet_texel(x: u32, y: u32) -> [u8; 4] {
        [x as u8, y as u8, ((x >> 8) | (y >> 8) << 4) as u8, 255]
    }

    const FABRIC_SHEET: &str = "assets/fabric/textures/gui/creative_buttons.png";

    /// An atlas of resources whose only texture is `path`, `side` texels square.
    fn atlas_with(path: &str, side: u32) -> HudAtlas {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut encoder = png::Encoder::new(std::fs::File::create(file).unwrap(), side, side);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let pixels: Vec<u8> = (0..side * side)
            .flat_map(|i| sheet_texel(i % side, i / side))
            .collect();
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
        let source =
            sunrise_assets::resource_source::ResourceSource::directory(dir.path().to_path_buf());
        HudAtlas::build(&source).unwrap()
    }

    #[test]
    fn page_arrows_are_fabrics_sheet_cells_when_the_resources_have_it() {
        let cells = [
            ("previous", (0, 0)),
            ("next", (10, 0)),
            ("previous_highlighted", (20, 0)),
            ("next_highlighted", (30, 0)),
            ("previous_disabled", (0, 12)),
            ("next_disabled", (10, 12)),
        ];
        // A higher-resolution pack's sheet is cut at the same places.
        for scale in [1, 2, 4] {
            let atlas = atlas_with(FABRIC_SHEET, 256 * scale);
            for (name, (u, v)) in cells {
                let (w, h) = (10 * scale, 12 * scale);
                let cell: Vec<_> = (0..w * h)
                    .map(|i| sheet_texel(u * scale + i % w, v * scale + i / w))
                    .collect();
                let drawn = texels(&atlas, arrow_rect(&atlas, name), (w, h));
                assert!(drawn == cell, "{name} at {scale}x");
            }
        }
        // Another texture of the namespace is not the sheet: Sunrise's own arrows.
        let own = atlas_with("assets/fabric/textures/gui/other_buttons.png", 256);
        for (name, _) in cells {
            let (.., art) = sunrise_client_render::creative_page_sprites::images()
                .find(|(id, ..)| *id == format!("sunrise:gui/creative_page_{name}"))
                .unwrap();
            let drawn = texels(&own, arrow_rect(&own, name), (10, 12));
            assert_eq!(drawn.as_flattened(), art, "{name}");
        }
    }

    #[test]
    fn page_arrows_draw_their_state_and_narrate() {
        let own = HudAtlas::build(&sunrise_assets::resource_source::ResourceSource::directory(
            "/nonexistent/sunrise-test-assets".into(),
        ))
        .unwrap();
        for atlas in [own, atlas_with(FABRIC_SHEET, 256)] {
            page_arrows_draw_from(&atlas);
        }
    }

    fn page_arrows_draw_from(atlas: &HudAtlas) {
        let sprite = |name: &str| {
            let rect = arrow_rect(atlas, name);
            [[rect.u0, rect.v0], [rect.u1, rect.v1]]
        };
        let origin = (100.0, 100.0);
        let (previous, next, outside) = ((275.0, 110.0), (285.0, 110.0), (0.0, 0.0));
        let saved = widgets::take();
        widgets::set_narrating(true);
        widgets::end_frame(720);
        for (frame, (page, at, sprites, cursor)) in [
            (0, outside, ["previous_disabled", "next"], Cursor::Arrow),
            (
                0,
                next,
                ["previous_disabled", "next_highlighted"],
                Cursor::PointingHand,
            ),
            (
                0,
                previous,
                ["previous_disabled", "next"],
                Cursor::NotAllowed,
            ),
            (1, outside, ["previous", "next_disabled"], Cursor::Arrow),
            (
                1,
                previous,
                ["previous_highlighted", "next_disabled"],
                Cursor::PointingHand,
            ),
            (1, next, ["previous", "next_disabled"], Cursor::NotAllowed),
        ]
        .into_iter()
        .enumerate()
        {
            widgets::begin_screen(|| ScreenInfo::new("creative", ""));
            let _ = widgets::take_cursor();
            let mut batch = HudBatch::scratch([400, 300]);
            draw_creative_page_arrows(&mut batch, atlas, origin, at, &creative(page));
            assert_eq!(widgets::take_cursor(), cursor, "case {frame}");
            // One quad each: the art is the arrow, with no label over it.
            let drawn: Vec<_> = batch
                .vertices
                .as_chunks::<6>()
                .0
                .iter()
                .map(|q| [q[0].uv, q[2].uv])
                .collect();
            assert_eq!(drawn, sprites.map(sprite), "case {frame}");
            widgets::end_frame(721 + frame as u64);
            let recorded: Vec<_> = widgets::last()
                .into_iter()
                .map(|w| (w.label, w.enabled))
                .collect();
            assert_eq!(recorded, [("<".into(), page == 1), (">".into(), page == 0)]);
            let narration = widgets::take_last_narration();
            let hovered: Vec<_> = narration.items.iter().map(|n| n.hovered).collect();
            assert_eq!(
                hovered,
                [Some(at == previous), Some(at == next)],
                "case {frame}"
            );
        }
        widgets::set_narrating(false);
        widgets::put(saved);
    }

    #[test]
    fn page_arrow_tooltip_counts_from_one() {
        let (shown, missed) = scoped(Language::load(&[], "en_us"), || {
            [0, 1].map(|page| creative_page_tooltip(&creative(page)).plain())
        });
        assert!(missed.is_empty(), "{missed:?}");
        assert_eq!(shown, ["Page 1/2", "Page 2/2"]);
    }
}
