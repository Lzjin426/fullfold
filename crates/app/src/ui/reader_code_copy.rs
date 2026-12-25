//! 阅读器代码块复制按钮（从 reader_blocks 拆出守住单文件红线）。

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use gpui_kit::assets::IconName;
use gpui_kit::base::text::CodeBlock;
use gpui_kit::component::{ActiveTheme, h_flex};
use gpui_kit::*;

use crate::palette::alpha_mul;
use crate::ui::widgets::icon_el;

// ---------- 代码块复制按钮 ----------

/// 每个代码块一个轻量反馈实体：点击复制内容，图标短暂变为对勾。
struct CodeCopyButton {
    code: SharedString,
    lang: Option<SharedString>,
    copied: bool,
}

impl CodeCopyButton {
    fn new(code: SharedString, lang: Option<SharedString>) -> Self {
        Self {
            code,
            lang,
            copied: false,
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.code.to_string()));
        self.copied = true;
        cx.notify();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1400))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        });
        task.detach();
    }
}

impl Render for CodeCopyButton {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let hover = alpha_mul(theme.foreground, 0.08);
        let active = theme.primary;
        let icon = if self.copied {
            IconName::Check
        } else {
            IconName::Copy
        };
        let color = if self.copied { active } else { muted };
        h_flex()
            .items_center()
            .gap(px(6.))
            .pr(px(2.))
            .children(self.lang.clone().map(|lang| {
                div()
                    .text_size(px(11.))
                    .text_color(muted)
                    .child(lang)
            }))
            .child(
                div()
                    .id("copy")
                    .w(px(22.))
                    .h(px(22.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(icon_el(icon, 13., color))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.copy(cx);
                    })),
            )
    }
}

fn copy_button_key(lang: Option<&str>, code: &str) -> ElementId {
    let mut hasher = DefaultHasher::new();
    lang.hash(&mut hasher);
    code.hash(&mut hasher);
    ElementId::Name(format!("reader-copy:{:x}", hasher.finish()).into())
}

/// 阅读器代码块动作：语言标签 + 复制按钮（点击后短暂显示对勾）。
pub(crate) fn code_block_actions()
-> impl Fn(&CodeBlock, &mut Window, &mut App) -> AnyElement + Send + Sync + 'static {
    |block: &CodeBlock, window: &mut Window, cx: &mut App| {
        let code = block.code();
        let lang = block.lang();
        let key = copy_button_key(lang.as_deref(), &code);
        let view = window.use_keyed_state(key, cx, move |_, _| CodeCopyButton::new(code, lang));
        view.into_any_element()
    }
}
