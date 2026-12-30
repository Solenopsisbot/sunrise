//! What the game asks of the loop that runs it.
//!
//! A window's game runs inside winit's event loop, and its methods used to take winit's
//! `ActiveEventLoop` only to stop the loop or to say when to wake next. A headless client
//! (#4951) has no display, so it cannot have that loop: it runs its own, and hands the same
//! methods this trait instead. winit's loop implements it, so a window's game is unchanged.

use std::time::{Duration, Instant};
use winit::event_loop::{ActiveEventLoop, ControlFlow};

#[cfg(any(target_os = "linux", test))]
const MISSING_DISPLAY_MESSAGE: &str = concat!(
    "No display server is configured. `--offscreen` still needs a display for rendering; ",
    "use `--headless` for control-only runs, or run `sunrise-ctl launch --offscreen` ",
    "under Xvfb to render."
);

#[cfg(any(target_os = "linux", test))]
fn has_display_server(
    display: Option<&std::ffi::OsStr>,
    wayland_display: Option<&std::ffi::OsStr>,
    wayland_socket: Option<&std::ffi::OsStr>,
) -> bool {
    [display, wayland_display, wayland_socket]
        .into_iter()
        .flatten()
        .any(|value| !value.is_empty())
}

#[cfg(any(target_os = "linux", test))]
fn display_requirement(
    headless: bool,
    display_configured: bool,
) -> std::result::Result<(), sunrise_gameplay_common::game::launch_api::UsageError> {
    if headless || display_configured {
        Ok(())
    } else {
        Err(sunrise_gameplay_common::game::launch_api::UsageError(
            MISSING_DISPLAY_MESSAGE.to_owned(),
        ))
    }
}

/// Refuses a windowed client start before winit can panic when Linux has no display configured.
/// A configured but broken display remains winit's error, and headless starts skip winit entirely.
pub(in crate::game) fn require_display_server(
    headless: bool,
) -> std::result::Result<(), sunrise_gameplay_common::game::launch_api::UsageError> {
    #[cfg(target_os = "linux")]
    {
        let display = std::env::var_os("DISPLAY");
        let wayland_display = std::env::var_os("WAYLAND_DISPLAY");
        let wayland_socket = std::env::var_os("WAYLAND_SOCKET");
        display_requirement(
            headless,
            has_display_server(
                display.as_deref(),
                wayland_display.as_deref(),
                wayland_socket.as_deref(),
            ),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = headless;
        Ok(())
    }
}

/// A successful frame only permits polling until the next idle iteration. If
/// the compositor stops delivering redraws, the old result must not keep the
/// loop spinning indefinitely. Offscreen frames are driven by the loop itself.
pub(in crate::game) fn redraw_flow(
    frame_drawn: &mut bool,
    offscreen: bool,
    now: Instant,
) -> ControlFlow {
    let drew_frame = std::mem::take(frame_drawn);
    if offscreen || drew_frame {
        ControlFlow::Poll
    } else {
        ControlFlow::WaitUntil(now + Duration::from_millis(16))
    }
}

pub trait EventLoopCtl {
    /// Ends the loop after the current iteration (`ActiveEventLoop::exit`).
    fn exit(&self);
    /// When the loop wakes next (`ActiveEventLoop::set_control_flow`).
    fn set_control_flow(&self, flow: ControlFlow);
}

impl EventLoopCtl for ActiveEventLoop {
    fn exit(&self) {
        ActiveEventLoop::exit(self);
    }
    fn set_control_flow(&self, flow: ControlFlow) {
        ActiveEventLoop::set_control_flow(self, flow);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_configuration_recognizes_x11_and_wayland() {
        use std::ffi::OsStr;

        assert!(!has_display_server(None, None, None));
        assert!(has_display_server(Some(OsStr::new(":0")), None, None));
        assert!(has_display_server(
            None,
            Some(OsStr::new("wayland-0")),
            None
        ));
        assert!(has_display_server(None, None, Some(OsStr::new("4"))));
        assert!(!has_display_server(Some(OsStr::new("")), None, None));
    }

    #[test]
    fn a_missing_display_is_a_usage_error_and_headless_bypasses_it() {
        let error = display_requirement(false, false).unwrap_err();
        assert_eq!(error.0, MISSING_DISPLAY_MESSAGE);
        assert!(display_requirement(true, false).is_ok());
        assert!(display_requirement(false, true).is_ok());
    }

    #[test]
    fn missing_redraw_waits_and_a_new_frame_resumes_polling() {
        let now = Instant::now();
        let mut frame_drawn = true;
        assert_eq!(redraw_flow(&mut frame_drawn, false, now), ControlFlow::Poll);
        assert_eq!(
            redraw_flow(&mut frame_drawn, false, now),
            ControlFlow::WaitUntil(now + Duration::from_millis(16))
        );
        frame_drawn = true;
        assert_eq!(redraw_flow(&mut frame_drawn, false, now), ControlFlow::Poll);
    }

    #[test]
    fn offscreen_keeps_polling_without_a_presented_frame() {
        let mut frame_drawn = false;
        assert_eq!(
            redraw_flow(&mut frame_drawn, true, Instant::now()),
            ControlFlow::Poll
        );
    }
}
