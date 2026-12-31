//! 窗口根层键盘绑定（主窗口与独立阅读窗共用同一套单源实现）：
//! 抓焦、IME 组字捕获（Esc/Enter 不穿透）、全局快捷键与阅读器按键入口。

use gpui_kit::component::input::{Enter, Escape};
use crate::*;

/// 把根层焦点、IME 捕获与按键路由挂到窗口根容器上。
pub(crate) fn bind_root_keys(root: Div, focus: &FocusHandle, cx: &mut Context<AppView>) -> Div {
    root.track_focus(focus)
        .capture_action::<Escape>(cx.listener(|this, _: &Escape, window, cx| {
            let composing = this.any_input_composing(cx);
            crate::app::key_scope::record_ime_action(
                composing,
                &this.window_controls.ime_key_consumed,
            );
            if composing {
                // Escape 仍放行给 InputState unmark；若下层 action 消费后跳过 keydown，
                // 由本轮 effect 末尾复位捕获标记与各层局部标记。
                this.schedule_ime_consumed_reset(window, cx);
            }
        }))
        .capture_action::<Enter>(cx.listener(|this, _: &Enter, _, cx| {
            let composing = this.any_input_composing(cx);
            if crate::app::key_scope::capture_ime_enter_action(
                composing,
                &this.window_controls.ime_key_consumed,
            ) {
                // Enter 组字确认不得让多行输入框插入换行或派发 PressEnter 提交；
                // gpui 会因 stop_propagation 跳过整个 keydown，不能留下等待 keydown
                // 消费的标记，必须在停传播前同步清零根标记与各层局部标记。
                this.clear_ime_consumed_markers();
                cx.stop_propagation();
            }
        }))
        .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
            // IME 组字中的 Esc/Enter 必须在最外层捕获阶段整层吞掉：
            // gpui InputState 的 Escape/Enter action 已先执行并 unmark，keydown
            // 时 `is_composing()` 往往已为 false；此处依赖 action 捕获阶段记下的标记，
            // 并先于 root_popup 等兄弟/冒泡监听处理，避免误关输入层、丢批注草稿或关闭浮层。
            let key = ev.keystroke.key.as_str();
            let ime_key = matches!(key, "escape" | "enter" | "return");
            let composing_now = ime_key && this.any_input_composing(cx);
            if crate::app::key_scope::consume_ime_keydown(
                key,
                &this.window_controls.ime_key_consumed,
                composing_now,
            ) {
                this.clear_ime_consumed_markers();
                cx.stop_propagation();
                return;
            }
            if this.video.close_guard_open {
                this.handle_key(ev, window, cx);
                cx.stop_propagation();
                return;
            }
            // 退出草稿确认层与右键/内联本地视频删除确认层：模态锁住背景，按键只在层内消费。
            if this.exit.draft_guard_open()
                || (this.storage.video_manager.confirm.is_some()
                    && !this.storage.video_manager.open)
            {
                this.handle_key(ev, window, cx);
                cx.stop_propagation();
                return;
            }
            if this.pair_prompt_modal_open() || !this.modal.recapture_queue.is_empty() {
                this.handle_key(ev, window, cx);
                cx.stop_propagation();
                return;
            }
            if this.migration.open {
                if !ev.is_held {
                    this.handle_migration_key(
                        ev.keystroke.key.as_str(),
                        ev.keystroke.modifiers.shift,
                        window,
                        cx,
                    );
                }
                cx.stop_propagation();
                return;
            }
            if ev.keystroke.key == "escape" && this.cancel_compare_drag(window, cx) {
                cx.stop_propagation();
                return;
            }
            if this.handle_shortcut_recording_capture(ev, cx) {
                cx.stop_propagation();
                return;
            }
            if this.handle_app_quit_shortcut(ev, window, cx) {
                return;
            }
            // 更新结果模态弹窗：捕获阶段独占按键，Esc 只关本层，Tab 只在本层按钮间切换。
            if this.updates.update_dialog.is_some() {
                this.handle_key(ev, window, cx);
                cx.stop_propagation();
                return;
            }
            if this.handle_app_menu_shortcut_capture(ev, window, cx) {
                return;
            }
            if this.handle_quick_jump_capture(ev, window, cx) {
                cx.stop_propagation();
                return;
            }
            if this.handle_focus_cycle(ev, window, cx)
                || this.handle_global_search_capture(ev, window, cx)
            {
                cx.stop_propagation();
            }
        }))
        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
            this.handle_key(ev, window, cx);
        }))
        .on_key_up(cx.listener(|this, ev: &KeyUpEvent, _, cx| {
            this.handle_key_up(ev, cx);
        }))
}
