//! Windows WebView2 鼠标输入转发与越界/stale capture 路由保护。

use gpui_kit::{DispatchEventResult, MouseButton, PlatformInput, Point, ScrollDelta};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows061::Win32::Foundation::POINT;
use windows061::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};

use super::PageGeometry;

/// Win32 虚拟键 → GPUI/keymap 规范键名（仅覆盖快捷键与常用编辑键）。
pub(super) fn vk_key_name(vk: u32, shift: bool) -> Option<String> {
    let key = match vk {
        0x41..=0x5A => ((b'a' + (vk - 0x41) as u8) as char).to_string(),
        0x30..=0x39 => ((b'0' + (vk - 0x30) as u8) as char).to_string(),
        0x70..=0x7B => format!("f{}", vk - 0x70 + 1),
        0x1B => "escape".to_string(),
        0x0D => "enter".to_string(),
        0x09 => "tab".to_string(),
        0x20 => "space".to_string(),
        0x08 => "backspace".to_string(),
        0x25 => "left".to_string(),
        0x26 => "up".to_string(),
        0x27 => "right".to_string(),
        0x28 => "down".to_string(),
        0x21 => "pageup".to_string(),
        0x22 => "pagedown".to_string(),
        0x24 => "home".to_string(),
        0x23 => "end".to_string(),
        0xBC => ",".to_string(),
        0xBD => "-".to_string(),
        0xBE => ".".to_string(),
        0xBF => if shift { "?".to_string() } else { "/".to_string() },
        0xBB => "=".to_string(),
        0xDB => "[".to_string(),
        0xDC => "\\".to_string(),
        0xDD => "]".to_string(),
        0xC0 => "`".to_string(),
        0xBA => ";".to_string(),
        0xDE => "'".to_string(),
        _ => return None,
    };
    Some(key)
}

fn key_down(vk: u32) -> bool {
    unsafe { GetKeyState(vk as i32) < 0 }
}

/// WebView 持有键盘焦点时仍需透传的全局快捷键：只认 keymap `Global` 作用域，
/// 普通输入/编辑键与视频控件键留在 WebView 内部，保持输入法/文本输入独占。
pub(super) fn should_forward_global_shortcut(vk: u32) -> bool {
    let shift = key_down(VK_SHIFT.0 as u32);
    let Some(key) = vk_key_name(vk, shift) else {
        return false;
    };
    let mods = crate::keymap::KeyMods {
        control: key_down(VK_CONTROL.0 as u32),
        platform: false,
        alt: key_down(VK_MENU.0 as u32),
        shift,
    };
    crate::keymap::global_command_matches(&key, mods, &crate::keymap::current_overrides())
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Geom {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) scale: f32,
    pub(super) visible: bool,
}

impl Default for Geom {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            scale: 1.0,
            visible: true,
        }
    }
}

pub(super) struct WinShared {
    pub(super) controller: Option<ICoreWebView2Controller>,
    pub(super) composition_controller: Option<ICoreWebView2CompositionController>,
    pub(super) webview: Option<ICoreWebView2>,
    pub(super) controller3: Option<ICoreWebView2Controller3>,
    pub(super) geom: Geom,
    pub(super) page_geom: Option<PageGeometry>,
    pub(super) parent_hwnd: isize,
    pub(super) local_capture: bool,
    pub(super) alive: bool,
}

impl WinShared {
    fn input_enabled(&self) -> bool {
        self.alive
            && self.geom.visible
            && self.geom.w > 0.5
            && self.geom.h > 0.5
            && self.composition_controller.is_some()
    }

    pub(super) fn handle_input(&mut self, event: &PlatformInput) -> DispatchEventResult {
        let pass = DispatchEventResult {
            propagate: true,
            default_prevented: false,
        };
        if !self.input_enabled() {
            return pass;
        }
        let Some(controller) = self.composition_controller.clone() else {
            return pass;
        };
        let geom = self.geom;
        let scale = if geom.scale.is_finite() && geom.scale > 0.0 {
            geom.scale
        } else {
            1.0
        };
        let event_pos = match event {
            PlatformInput::MouseDown(m) => m.position,
            PlatformInput::MouseUp(m) => m.position,
            PlatformInput::MouseMove(m) => m.position,
            PlatformInput::MouseExited(m) => m.position,
            PlatformInput::Scroll(m) => m.position,
            _ => return pass,
        };
        let kind = match event {
            PlatformInput::MouseDown(_) => super::state::PointerKind::Down,
            PlatformInput::MouseUp(_) => super::state::PointerKind::Up,
            PlatformInput::MouseMove(_) => super::state::PointerKind::Move,
            PlatformInput::MouseExited(_) => super::state::PointerKind::Exit,
            PlatformInput::Scroll(_) => super::state::PointerKind::Scroll,
            _ => return pass,
        };
        let decision = super::state::native_pointer_decision(
            (event_pos.x.as_f32(), event_pos.y.as_f32()),
            super::LogicalRect::new(geom.x, geom.y, geom.w, geom.h),
            self.geom.visible,
            self.local_capture,
            kind,
        );
        if let Some(capture) = decision.set_capture {
            self.local_capture = capture;
        }
        // 防越界误投：stale capture 或鼠标在 native surface 外的点击/滚轮绝不能
        // 夹紧成 (0,0) 丢给 WebView2（会误触播放器控件）；拖拽中的 move/up 允许夹紧。
        if !decision.forward && kind != super::state::PointerKind::Exit {
            return pass;
        }
        let to_point = |pos: Point<gpui_kit::Pixels>| -> POINT {
            let rx = ((pos.x.as_f32() - geom.x) * scale).round();
            let ry = ((pos.y.as_f32() - geom.y) * scale).round();
            let max_x = ((geom.w * scale).round() as i32 - 1).max(0);
            let max_y = ((geom.h * scale).round() as i32 - 1).max(0);
            POINT {
                x: (rx as i32).clamp(0, max_x),
                y: (ry as i32).clamp(0, max_y),
            }
        };
        let keys_left = COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_LEFT_BUTTON;
        let keys_none = COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE;
        let send = |kind: COREWEBVIEW2_MOUSE_EVENT_KIND,
                    keys: COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS,
                    data: u32,
                    pt: POINT| {
            unsafe {
                let _ = controller.SendMouseInput(kind, keys, data, pt);
            }
        };
        match event {
            PlatformInput::MouseMove(m) => {
                let keys = if m.pressed_button == Some(MouseButton::Left) {
                    keys_left
                } else {
                    keys_none
                };
                send(COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE, keys, 0, to_point(m.position));
            }
            PlatformInput::MouseDown(m) => {
                if let Some(ctrl) = self.controller.clone() {
                    unsafe {
                        let _ = ctrl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                    }
                }
                let (kind, keys) = match m.button {
                    MouseButton::Left => (
                        COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN,
                        keys_left,
                    ),
                    MouseButton::Right => (
                        COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_DOWN,
                        COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_RIGHT_BUTTON,
                    ),
                    MouseButton::Middle => (
                        COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_DOWN,
                        COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_MIDDLE_BUTTON,
                    ),
                    MouseButton::Navigate(_) => return pass,
                };
                send(kind, keys, 0, to_point(m.position));
            }
            PlatformInput::MouseUp(m) => {
                let (kind, keys) = match m.button {
                    MouseButton::Left => (COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_UP, keys_none),
                    MouseButton::Right => (
                        COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_UP,
                        keys_none,
                    ),
                    MouseButton::Middle => (
                        COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_UP,
                        keys_none,
                    ),
                    MouseButton::Navigate(_) => return pass,
                };
                send(kind, keys, 0, to_point(m.position));
            }
            PlatformInput::MouseExited(m) => {
                send(
                    COREWEBVIEW2_MOUSE_EVENT_KIND_LEAVE,
                    keys_none,
                    0,
                    to_point(m.position),
                );
            }
            PlatformInput::Scroll(s) => {
                // GPUI 与 Win32 的滚轮符号一致（负 = 向下），直接传给 WebView2；
                // 像素手势按 1 行 ≈ 16px 换算成滚轮刻度。
                let units = match s.delta {
                    ScrollDelta::Lines(p) => p.y * 120.0,
                    ScrollDelta::Pixels(p) => p.y.as_f32() * 7.5,
                    ScrollDelta::Pages(p) => p.y * 120.0,
                };
                let data = units.round() as i32 as u32;
                send(
                    COREWEBVIEW2_MOUSE_EVENT_KIND_WHEEL,
                    keys_none,
                    data,
                    to_point(s.position),
                );
            }
            _ => {}
        }
        pass
    }
}



#[cfg(test)]
mod tests {
    use super::vk_key_name;

    #[test]
    fn maps_shortcut_virtual_keys_to_keymap_names() {
        assert_eq!(vk_key_name(0x46, false).as_deref(), Some("f"));
        assert_eq!(vk_key_name(0x31, false).as_deref(), Some("1"));
        assert_eq!(vk_key_name(0xBF, true).as_deref(), Some("?"));
        assert_eq!(vk_key_name(0xDC, false).as_deref(), Some("\\"));
        assert_eq!(vk_key_name(0x70, false).as_deref(), Some("f1"));
        assert_eq!(vk_key_name(0x1B, false).as_deref(), Some("escape"));
        assert_eq!(vk_key_name(0x10, false), None);
    }
}
