//! Test fixture window used by the isolated GNOME bridge tests.
//! Opens a frameless GPUI window with the production app_id and logs activation changes.

use gpui::{
    App, Bounds, Context, FocusHandle, Focusable, QuitMode, Render, Subscription, Window,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowOptions, div, prelude::*,
    px, rgba, size,
};
use gpui_platform::application;

struct ProbeView {
    focus_handle: FocusHandle,
    _activation: Subscription,
}

impl ProbeView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let _activation = cx.observe_window_activation(window, |_this, window, _cx| {
            eprintln!("[probe] active={}", window.is_window_active());
        });
        Self {
            focus_handle,
            _activation,
        }
    }
}

impl Focusable for ProbeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ProbeView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x18181cf5))
            .rounded(px(14.))
            .track_focus(&self.focus_handle)
            .child("clip-kit probe")
    }
}

fn main() {
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(440.), px(620.)), cx);
            let opening = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: None,
                    window_background: WindowBackgroundAppearance::Transparent,
                    window_decorations: Some(WindowDecorations::Client),
                    app_id: Some("org.clipkit.ClipKit".to_owned()),
                    is_resizable: false,
                    focus: true,
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| ProbeView::new(window, cx)),
            );
            cx.spawn(async move |cx| match opening.await {
                Ok(handle) => {
                    let _ = cx.update(|cx| {
                        handle.update(cx, |_, window, _| {
                            window.on_next_frame(move |_, _| {
                                eprintln!("[probe] window opened");
                            });
                        })
                    });
                }
                Err(error) => eprintln!("[probe] open failed: {error:#}"),
            })
            .detach();
        });
}
