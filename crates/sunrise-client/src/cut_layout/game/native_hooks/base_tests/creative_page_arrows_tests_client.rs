use super::*;
use mod_api::text::TextContent;
use sunrise_client::widgets;
use sunrise_client_gameplay::game::client_side::native_client_session::tests::logged_client;
use sunrise_client_gameplay::game::{ClientGame, ClientTurn};

/// Every tooltip line drawn, as its key and arguments.
struct TooltipLog(Arc<Mutex<Vec<String>>>);

#[mod_api::__subscriptions]
impl Hooks for TooltipLog {
    fn render_tooltip_pre(
        &self,
        _: &dyn ClientHost,
        event: &mut mod_api::RenderTooltipPreEvent<'_>,
    ) -> Flow {
        let lines = event.components.iter().filter_map(|c| c.as_text());
        self.0
            .lock()
            .unwrap()
            .extend(lines.map(|(text, _)| words(text)));
        Flow::Continue
    }
}

fn words(text: &ApiText) -> String {
    match &text.content {
        TextContent::Literal(literal) => literal.clone(),
        TextContent::Translatable { key, arguments, .. } => {
            let arguments: Vec<_> = arguments.iter().map(words).collect();
            format!("{key} {}", arguments.join("/"))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
#[ignore = "daily"]
fn page_arrows_and_keys_turn_the_creative_tabs() {
    if run_fresh_cases(
        "cut_layout::game::client_side::native_hooks_client::base::screen_widgets_tests::creative_page_arrows::page_arrows_and_keys_turn_the_creative_tabs",
        "SUNRISE_CREATIVE_PAGE_ARROWS_CHILD",
        &["window"],
    ) {
        return;
    }
    let tooltips = Arc::new(Mutex::new(Vec::new()));
    let log = TooltipLog(tooltips.clone());
    let mods = vec![ModEntry::new("tooltip_log", Box::new(log))].into();
    with_mods(mods, || {
        with_client_game(|game| {
            game.with_here(|game, lp| {
                let (_el, id) = attach_offscreen_window(game, lp);
                let player = std::mem::take(&mut lp.common.pl.player);
                let _pipe = logged_client(game, lp);
                lp.common.pl.player = player;
                game.client.remote.as_mut().unwrap().level_load.finish();
                game.set_local_mode(lp, sunrise_command::args::GameMode::Creative);
                game.open_player_inventory(lp);
                assert_eq!(game.client.screen, Screen::Creative);
                let batch = HudBatch::new([640, 480], game.client.settings.gui_scale_inputs());
                let (ox, oy) = game.inventory_origin(lp, &batch);
                let (previous, next) = ((ox + 176.0, oy + 10.0), (ox + 186.0, oy + 10.0));
                let mut frame = 91_000;
                // The arrows drawn with the pointer at `at`, and the tooltip there.
                let mut draw = |game: &mut ClientGame<'_>, lp: &mut ClientTurn, at: (f32, f32)| {
                    move_mouse(game, lp, id, at.0.into(), at.1.into());
                    frame += 1;
                    input_routing::publish_frame(game, lp, frame);
                    let arrows: Vec<_> = widgets::last()
                        .into_iter()
                        .filter(|w| w.label == "<" || w.label == ">")
                        .map(|w| (w.label, w.enabled))
                        .collect();
                    (arrows, std::mem::take(&mut *tooltips.lock().unwrap()))
                };
                let arrows = |back, on| vec![("<".to_owned(), back), (">".to_owned(), on)];
                let page = |shown: &[&str]| -> Vec<String> {
                    let line = |at: &&str| format!("fabric.gui.creativeTabPage {at}");
                    shown.iter().map(line).collect()
                };
                let shown = |game: &ClientGame<'_>| {
                    let creative = &game.client.creative_screen.0;
                    (creative.page, creative.tab().id.clone())
                };
                let click = |game: &mut ClientGame<'_>, lp: &mut ClientTurn, button| {
                    send_mouse_button(game, lp, id, button, true);
                    send_mouse_button(game, lp, id, button, false);
                };
                let key = |game: &mut ClientGame<'_>, lp: &mut ClientTurn, name: &str| {
                    send_key_control(game, lp, &format!("key {name} down"));
                    send_key_control(game, lp, &format!("key {name} up"));
                };

                // Vanilla's tabs fill one page: no arrows, no tooltip.
                assert_eq!(game.client.creative_screen.0.pages(), 1);
                assert_eq!(draw(game, lp, next), (vec![], page(&[])));

                let mut extra = game.client.creative_screen.0.tabs[0].clone();
                extra.id = "test:extra".into();
                extra.page = 1;
                game.client.creative_screen.0.tabs.push(extra);
                let first = (0, "minecraft:building_blocks".to_owned());
                let second = (1, "test:extra".to_owned());
                assert_eq!(shown(game), first);

                assert_eq!(draw(game, lp, (1.0, 1.0)), (arrows(false, true), page(&[])));
                let hover = draw(game, lp, previous);
                assert_eq!(hover, (arrows(false, true), page(&["1/2"])));
                click(game, lp, MouseButton::Left);
                assert_eq!(shown(game), first, "an inactive arrow turns nothing");
                let hover = draw(game, lp, next);
                assert_eq!(hover, (arrows(false, true), page(&["1/2"])));
                click(game, lp, MouseButton::Right);
                assert_eq!(shown(game), first, "only the left button presses an arrow");
                click(game, lp, MouseButton::Left);
                assert_eq!(shown(game), second);
                let hover = draw(game, lp, next);
                assert_eq!(hover, (arrows(true, false), page(&["2/2"])));
                draw(game, lp, previous);
                click(game, lp, MouseButton::Left);
                assert_eq!(shown(game), first);

                key(game, lp, "pageup");
                assert_eq!(shown(game), first);
                key(game, lp, "pagedown");
                assert_eq!(shown(game), second);
                key(game, lp, "pagedown");
                assert_eq!(shown(game), second);

                // The search box has the focus, and the keys still turn the page under it.
                let search = game.client.creative_screen.0.search_tab().unwrap();
                game.client.creative_screen.0.select(search);
                game.client.creative_screen.0.search.set_value("stone");
                key(game, lp, "pageup");
                assert_eq!(shown(game), (0, "minecraft:search".to_owned()));
                assert_eq!(game.client.creative_screen.0.search.value, "stone");

                // The screen opens on the page of the tab it had.
                key(game, lp, "pagedown");
                let extra = game.client.creative_screen.0.tabs.len() - 1;
                game.client.creative_screen.0.select(extra);
                game.client.creative_screen.0.page = 0;
                game.open_player_inventory(lp);
                assert_eq!(shown(game), second);
            });
        })
    });
}
