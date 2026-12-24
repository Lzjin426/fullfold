//! 云同步表单输入框实体：按当前表单场景创建一组 `InputState`，并与草稿双向同步。

use super::*;
use gpui_kit::component::input::InputState;

impl AppView {
    /// 当前已创建的云同步输入框（IME 组字检查/按键拦截用）。
    pub(crate) fn cloud_sync_input_entities(&self) -> Vec<Entity<InputState>> {
        self.window_controls
            .cloud_sync_inputs
            .as_ref()
            .map(|set| set.fields.clone())
            .unwrap_or_default()
    }

    /// 云同步输入框是否正在 IME 组字。
    pub(crate) fn cloud_sync_inputs_composing(&self, cx: &App) -> bool {
        self.window_controls
            .cloud_sync_inputs
            .as_ref()
            .is_some_and(|set| set.fields.iter().any(|input| input.read(cx).is_composing()))
    }

    /// 确保当前表单场景的输入框与草稿一致，返回按字段顺序排列的实体。
    pub(super) fn cloud_sync_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Entity<InputState>> {
        let Some(scene) = self.window_controls.cloud_sync_ui.form_scene() else {
            self.window_controls.cloud_sync_inputs = None;
            return Vec::new();
        };
        self.window_controls.cloud_sync_ui.ensure_draft(scene);
        let specs = crate::state::cloud_sync::field_specs(scene);
        let Some(draft) = self.window_controls.cloud_sync_ui.draft(scene) else {
            return Vec::new();
        };
        let secret_visible = draft.secret_visible();
        let initial: Vec<(String, String, bool)> = specs
            .iter()
            .enumerate()
            .map(|(index, spec)| {
                (
                    draft.field(index).to_string(),
                    spec.placeholder.to_string(),
                    spec.secret && !secret_visible,
                )
            })
            .collect();
        let rebuild = match &self.window_controls.cloud_sync_inputs {
            Some(set) => set.scene != scene || set.fields.len() != specs.len(),
            None => true,
        };
        if rebuild {
            let mut fields = Vec::with_capacity(specs.len());
            let mut subs = Vec::with_capacity(specs.len());
            for (index, (value, placeholder, masked)) in initial.iter().cloned().enumerate() {
                let w = &mut *window;
                let input = cx.new(move |cx| {
                    let mut state = InputState::new(w, cx)
                        .placeholder(placeholder)
                        .masked(masked);
                    state.set_value(value, w, cx);
                    state
                });
                let sub = cx.observe(&input, move |this, input, cx| {
                    let value = input.read(cx).value().to_string();
                    this.cloud_sync_edit_field(index, value, cx);
                });
                fields.push(input);
                subs.push(sub);
            }
            self.window_controls.cloud_sync_inputs =
                Some(crate::state::window_controls::CloudSyncInputSet {
                    scene,
                    fields,
                    subs,
                });
        }
        let fields = self
            .window_controls
            .cloud_sync_inputs
            .as_ref()
            .map(|set| set.fields.clone())
            .unwrap_or_default();
        // 回填/显示切换后把草稿值同步回输入框（值相同则 no-op，不触发失效）。
        for (index, input) in fields.iter().enumerate() {
            let Some((value, _, masked)) = initial.get(index) else {
                continue;
            };
            if input.read(cx).value().as_ref() != value.as_str() {
                input.update(cx, |state, cx| state.set_value(value.clone(), window, cx));
            }
            if input.read(cx).presentation().is_masked() != *masked {
                input.update(cx, |state, cx| state.set_masked(*masked, window, cx));
            }
        }
        fields
    }
}
