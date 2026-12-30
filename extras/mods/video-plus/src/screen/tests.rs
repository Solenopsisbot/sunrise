use super::*;
use mod_api::client::widgets::{
    ButtonSprites, ScreenChild, ScreenWidgetId, TextField, WidgetTooltip,
};
use mod_api::prelude::{ClientOptionsClientHost, ScreensClientHost};
use mod_api::{ClientGraphicsOptions, RenderControlCapabilities, RenderControlsState, ScreenId};
use std::cell::Cell;
use std::time::Duration;

// Keep actual mounted list widgets and the per-screen child IDs independently of the overlay's.
#[derive(Default)]
struct Mounted {
    children: Vec<ScreenChild>,
    list: Option<(ScreenWidgetId, Box<dyn ScreenWidget>)>,
    next: u64,
    removed: usize,
}

impl Mounted {
    fn add_child(&mut self, rect: [f32; 4], message: Option<Text>) -> ScreenWidgetId {
        self.next += 1;
        let id = ScreenWidgetId::from_raw(self.next);
        self.children.push(ScreenChild::new(id, rect, message));
        id
    }
}

impl ScreenWidgets for Mounted {
    fn children(&self) -> &[ScreenChild] {
        &self.children
    }
    fn add_button(&mut self, button: Button) -> ScreenWidgetId {
        self.add_child(button.state().rect, Some(button.state().message.clone()))
    }
    fn add_text_field(&mut self, _: TextField) -> ScreenWidgetId {
        unreachable!()
    }
    fn add_widget(&mut self, widget: Box<dyn ScreenWidget>) -> ScreenWidgetId {
        let id = self.add_child(widget.bounds(), None);
        assert!(self.list.replace((id, widget)).is_none());
        id
    }
    fn set_initial_focus(&mut self, _: ScreenWidgetId) -> bool {
        unreachable!()
    }
    fn remove(&mut self, id: ScreenWidgetId) -> bool {
        let Some(pos) = self.children.iter().position(|child| child.id == id) else {
            return false;
        };
        self.children.remove(pos);
        if self
            .list
            .as_ref()
            .is_some_and(|(list_id, _)| *list_id == id)
        {
            self.list = None;
        }
        self.removed += 1;
        true
    }
    fn clear(&mut self) {
        unreachable!()
    }
    fn set_bounds(&mut self, _: ScreenWidgetId, _: [f32; 4]) -> bool {
        unreachable!()
    }
    fn set_message(&mut self, _: ScreenWidgetId, _: Text) -> bool {
        unreachable!()
    }
    fn set_active(&mut self, _: ScreenWidgetId, _: bool) -> bool {
        unreachable!()
    }
    fn set_visible(&mut self, _: ScreenWidgetId, _: bool) -> bool {
        unreachable!()
    }
    fn set_alpha(&mut self, _: ScreenWidgetId, _: f32) -> bool {
        unreachable!()
    }
    fn set_label_text_color(&mut self, _: ScreenWidgetId, _: Option<u32>) -> bool {
        unreachable!()
    }
    fn set_tooltip(&mut self, _: ScreenWidgetId, _: Option<WidgetTooltip>) -> bool {
        unreachable!()
    }
    fn set_tooltip_delay(&mut self, _: ScreenWidgetId, _: Duration) -> bool {
        unreachable!()
    }
    fn set_tab_order_group(&mut self, _: ScreenWidgetId, _: i32) -> bool {
        unreachable!()
    }
    fn set_sprites(&mut self, _: ScreenWidgetId, _: Option<ButtonSprites>) -> bool {
        unreachable!()
    }
    fn set_override_render_highlighted_sprite(
        &mut self,
        _: ScreenWidgetId,
        _: Option<bool>,
    ) -> bool {
        unreachable!()
    }
    fn press(&mut self, _: ScreenWidgetId) -> bool {
        unreachable!()
    }
}

#[derive(Default)]
struct Host {
    owner: Option<&'static str>,
    foreground: Option<&'static str>,
    owner_reads: Cell<usize>,
    observed_reads: Cell<usize>,
    video: Mounted,
    dialog: Mounted,
    controls: RenderControlsState,
    sky_changes: Vec<bool>,
}

impl mod_api::Host for Host {}
mod_api::impl_host_areas!(Host);
impl ClientHost for Host {}
mod_api::impl_client_host_areas!(Host, except(screens, client_options));

impl ScreensClientHost for Host {
    fn mod_screen(&self) -> Option<&str> {
        self.owner_reads.set(self.owner_reads.get() + 1);
        self.owner
    }
    fn observed_screen_id(&self) -> Option<ScreenId> {
        self.observed_reads.set(self.observed_reads.get() + 1);
        self.foreground.map(|id| ScreenId { id: id.to_owned() })
    }
    fn screen_widgets(&mut self) -> Option<&mut dyn ScreenWidgets> {
        match self.foreground {
            Some("mod") => Some(&mut self.video),
            Some("dialog") => Some(&mut self.dialog),
            _ => None,
        }
    }
}

impl ClientOptionsClientHost for Host {
    fn render_controls(&self) -> RenderControlsState {
        self.controls
    }
    fn render_control_capabilities(&self) -> RenderControlCapabilities {
        RenderControlCapabilities::default()
    }
    fn graphics_options(&self) -> ClientGraphicsOptions {
        ClientGraphicsOptions {
            fov: 70.0,
            render_distance: 12,
            simulation_distance: 8,
            brightness: 0.5,
            max_fps: 60,
            vsync: false,
            fullscreen: false,
            view_bobbing: true,
            smooth_lighting: true,
            particles: 0,
            entity_distance: 1.0,
            biome_blend: 2,
        }
    }
    fn apply_render_controls(&mut self, change: &RenderControlsChange) {
        if let Some(value) = change.sky {
            self.controls.sky = value;
            self.sky_changes.push(value);
        }
    }
}

impl Host {
    fn mount_video(&mut self, state: &Arc<ScreenState>) {
        self.owner = Some(MOD_ID);
        self.foreground = Some("mod");
        let mut video = std::mem::take(&mut self.video);
        mount_from_init(self, &mut video, state, [0.0, 0.0, 320.0, 240.0], false);
        self.video = video;
    }

    fn click_sky(&mut self) {
        let (id, mut list) = self.video.list.take().unwrap();
        assert!(list.mouse_clicked(self, [20.0, 60.0], 0, 0, false));
        list.mouse_released(self, [20.0, 60.0], 0, 0);
        self.video.list = Some((id, list));
    }
}

#[test]
fn idle_refresh_does_not_query_host() {
    let state = Arc::new(ScreenState::default());
    let mut host = Host::default();
    apply_pending_rebuild(&mut host, &state);
    assert_eq!(host.owner_reads.get(), 0);
    assert_eq!(host.observed_reads.get(), 0);
}

#[test]
fn mounted_refresh_waits_for_dialog_and_coalesces_live_input() {
    let state = Arc::new(ScreenState::default());
    state.layout.lock().unwrap().tab = Tab::Quality;
    let mut host = Host::default();
    host.mount_video(&state);
    let before = host.video.list.as_ref().unwrap().0;
    let initial_children = host.video.children.len();
    let initial_sky = host.controls.sky;
    host.click_sky();
    host.click_sky();
    assert_eq!(host.sky_changes, [!initial_sky, initial_sky]);
    assert_eq!(host.video.list.as_ref().unwrap().0, before);
    let dialog_button = host.dialog.add_button(Button::inactive(
        [0.0, 0.0, 10.0, 10.0],
        Text::literal("dialog"),
    ));
    host.foreground = None; // The covered screen may temporarily have no observed view.
    apply_pending_rebuild(&mut host, &state);
    assert!(state.rebuild_pending.load(Ordering::Acquire));
    assert_eq!(host.video.removed, 0);
    host.foreground = Some("dialog");
    apply_pending_rebuild(&mut host, &state);
    assert!(state.rebuild_pending.load(Ordering::Acquire));
    assert_eq!(host.dialog.children[0].id, dialog_button);
    assert_eq!(host.dialog.removed, 0);
    assert_eq!(host.video.removed, 0);
    host.foreground = Some("mod");
    apply_pending_rebuild(&mut host, &state);
    assert_eq!(host.video.removed, initial_children);
    assert_ne!(host.video.list.as_ref().unwrap().0, before);
    assert!(!state.rebuild_pending.load(Ordering::Acquire));
    assert_eq!(host.controls.sky, initial_sky);
    apply_pending_rebuild(&mut host, &state);
    assert_eq!(host.video.removed, initial_children);
}

#[test]
fn pending_refresh_is_discarded_on_close_and_reopen() {
    let state = Arc::new(ScreenState::default());
    state.layout.lock().unwrap().tab = Tab::Quality;
    let mut host = Host::default();
    host.mount_video(&state);
    host.click_sky();
    host.owner = None;
    host.foreground = None;
    apply_pending_rebuild(&mut host, &state);
    assert!(!state.rebuild_pending.load(Ordering::Acquire));
    assert_eq!(host.video.removed, 0);
    host.video = Mounted::default();
    host.mount_video(&state);
    apply_pending_rebuild(&mut host, &state);
    assert_eq!(host.video.removed, 0);
}
