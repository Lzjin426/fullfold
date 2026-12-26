//! 主题偏好跨窗同步：主窗与已打开的独立阅读窗共用同一份主题/调色板。
//!
//! 任一窗口切换主题 → 本窗立即生效并落盘 → 主窗把同一偏好扇出到其它已开独立窗；
//! 独立窗发起时先经主窗更新主窗与其余独立窗，避免回环；不改变工作树外任何状态。

use crate::*;

impl AppView {
    /// 仅把主题应用到当前窗口（不落盘、不扇出），主窗与独立窗共用。
    pub(crate) fn apply_theme_pref_local(&mut self, pref: ThemePref, cx: &mut Context<Self>) {
        self.theme_pref = pref;
        self.settings.theme = pref.as_str().to_string();
        apply_theme(self.theme_pref, cx);
        self.palette = resolve_palette(self.theme_pref, cx);
        self.sync_clip_highlights(cx);
        // 设置里「主题外观」滑块与偏好同源：从当前相位接力；减少动态效果时直接落位。
        let theme_target = match self.theme_pref {
            ThemePref::Light => 0.0,
            ThemePref::Dark => 0.5,
            ThemePref::System => 1.0,
        };
        self.presentation.settings_theme_slide.set(
            theme_target,
            (cx.reduce_motion() || !crate::motion::ui_motion_enabled()),
            Instant::now(),
        );
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 同伴窗口切换主题时同步本窗（不落盘、不再扇出，避免回环）。
    pub(crate) fn apply_theme_pref_from_peer(&mut self, pref: ThemePref, cx: &mut Context<Self>) {
        if self.theme_pref == pref {
            return;
        }
        self.apply_theme_pref_local(pref, cx);
    }

    /// 主窗把主题偏好扇出到除 `skip_key` 外的全部已开独立窗（wasm 无独立窗登记）。
    pub(crate) fn broadcast_theme_pref_to_popouts(
        &mut self,
        pref: ThemePref,
        skip_key: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        #[cfg(not(target_family = "wasm"))]
        {
            if self.popout_windows.entries.is_empty() {
                return;
            }
            self.prune_reader_popouts(cx);
            let targets: Vec<(gpui_kit::AnyWindowHandle, WeakEntity<AppView>)> = self
                .popout_windows
                .entries
                .iter()
                .filter(|entry| Some(entry.key.as_str()) != skip_key)
                .map(|entry| (entry.handle, entry.view.clone()))
                .collect();
            for (handle, weak) in targets {
                let _ = handle.update(cx, |_, _window, cx| {
                    if let Some(view) = weak.upgrade() {
                        view.update(cx, |popout, cx| {
                            popout.apply_theme_pref_from_peer(pref, cx);
                        });
                    }
                });
            }
        }
        #[cfg(target_family = "wasm")]
        let _ = (pref, skip_key, cx);
    }

    /// 任一窗口的主题切换入口：主窗直接扇出；独立窗先通知主窗，再由主窗扇出其余独立窗。
    pub(crate) fn broadcast_theme_pref(&mut self, pref: ThemePref, cx: &mut Context<Self>) {
        if let Some(pop_key) = self.reader_popout.as_ref().map(|pop| pop.key.clone()) {
            #[cfg(not(target_family = "wasm"))]
            if let Some(main) = crate::app::run::main_window(cx) {
                let _ = main.handle.update(cx, |_, _window, cx| {
                    let _ = main.view.update(cx, |main, cx| {
                        main.apply_theme_pref_from_peer(pref, cx);
                        main.broadcast_theme_pref_to_popouts(pref, Some(&pop_key), cx);
                    });
                });
            }
            #[cfg(target_family = "wasm")]
            let _ = (pref, pop_key);
            return;
        }
        self.broadcast_theme_pref_to_popouts(pref, None, cx);
    }
}
