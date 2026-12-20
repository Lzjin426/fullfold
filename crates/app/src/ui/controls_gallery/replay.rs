use super::*;

// A finite, opt-in window-local walkthrough for background screenshots.
// Never posts global events or takes focus from another application.
pub(super) fn run(window: &mut Window, cx: &mut Context<AppView>) {
    cx.spawn_in(window, async move |_, cx| {
        for step in [
            "right", "right", "space", "right", "right", "enter", "hover", "leave", "escape",
            "right", "right", "load", "t", "right", "right", "left", "left", "left", "left",
            "enter", "hover", "leave", "escape",
        ] {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1400))
                .await;
            if cx
                .update(|w, cx| match step {
                    "hover" | "leave" | "load" => {
                        let size = w.viewport_size();
                        let position = match step {
                            "hover" => {
                                point(size.width / 2. - px(120.), size.height / 2. - px(177.))
                            }
                            "load" => point(px(410.), px(155.)),
                            _ => point(px(15.), px(30.)),
                        };
                        w.dispatch_event(
                            PlatformInput::MouseMove(MouseMoveEvent {
                                position,
                                ..Default::default()
                            }),
                            cx,
                        );
                        if step == "load" {
                            w.dispatch_event(
                                PlatformInput::MouseDown(MouseDownEvent {
                                    position,
                                    button: MouseButton::Left,
                                    click_count: 1,
                                    ..Default::default()
                                }),
                                cx,
                            );
                            w.dispatch_event(
                                PlatformInput::MouseUp(MouseUpEvent {
                                    position,
                                    button: MouseButton::Left,
                                    click_count: 1,
                                    ..Default::default()
                                }),
                                cx,
                            );
                        }
                    }
                    _ => {
                        w.dispatch_keystroke(Keystroke::parse(step).unwrap(), cx);
                    }
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}
