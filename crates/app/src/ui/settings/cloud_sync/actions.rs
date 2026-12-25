//! 设置 › 云同步：页面跳转、表单测试/保存/配对、部署启动、设备配对码、断开确认与历史入口。

use super::*;
use std::time::Duration;

impl AppView {
    // ---------- 页面进入/离开 ----------

    /// 进入 设置 › 云同步：清空旧表单/测试/弹层并按当前连接态落位，触发一次本地刷新。
    pub(crate) fn cloud_sync_enter_settings(&mut self, cx: &mut Context<Self>) {
        let connected = self.cloud_sync.connected();
        let scope = self.cloud_sync.scope_view();
        self.window_controls
            .cloud_sync_ui
            .reset_for_entry_with_scope(connected, &scope);
        self.window_controls.cloud_sync_inputs = None;
        self.cloud_sync.test_feedback = None;
        self.cloud_sync.selfhost_error = None;
        if connected {
            let selection = self.cloud_sync.sync_scope;
            self.cloud_sync_request_capacity(selection, cx);
        }
        self.cloud_sync_refresh(cx);
        self.cloud_sync_deploy_load(cx);
        cx.notify();
    }

    /// 设置页签切换入口：进入云同步页清理旧表单/测试态并刷新，离开时清空草稿。
    pub(crate) fn cloud_sync_on_settings_open(
        &mut self,
        tab: crate::ui::settings_modal::SettingsTab,
        cx: &mut Context<Self>,
    ) {
        use crate::ui::settings_modal::SettingsTab;
        let prev = self.window_controls.settings_tab;
        if tab == SettingsTab::CloudSync && prev != Some(SettingsTab::CloudSync) {
            self.cloud_sync_enter_settings(cx);
        } else if prev == Some(SettingsTab::CloudSync) && tab != SettingsTab::CloudSync {
            self.cloud_sync_leave_settings();
        }
    }

    /// 离开 设置 › 云同步（切页签/关闭设置）：清空表单与密钥草稿，停止本地记时。
    pub(crate) fn cloud_sync_leave_settings(&mut self) {
        self.cloud_sync_deploy_leave_wizard();
        self.window_controls.cloud_sync_ui.reset_on_close();
        self.window_controls.cloud_sync_inputs = None;
        self.cloud_sync.hide_revealed_connection_key();
    }

    /// 换库时复位云同步设置页 UI 子状态。
    pub(crate) fn cloud_sync_reset_ui_for_library(&mut self) {
        self.window_controls.cloud_sync_ui.reset_for_library();
        self.window_controls.cloud_sync_inputs = None;
    }

    // ---------- 场景导航 ----------

    /// 进入某张表单/向导（确保草稿存在并压入返回栈）。
    pub(super) fn cloud_sync_open_form(&mut self, scene: CloudSyncScene, cx: &mut Context<Self>) {
        if !scene.is_form() {
            return;
        }
        if scene != CloudSyncScene::DeployWizard {
            self.cloud_sync_deploy_leave_wizard();
        }
        self.window_controls.cloud_sync_ui.ensure_draft(scene);
        self.window_controls.cloud_sync_ui.navigate(scene);
        self.window_controls.cloud_sync_inputs = None;
        self.cloud_sync.selfhost_error = None;
        self.cloud_sync.test_feedback = None;
        cx.notify();
    }

    /// 从运行态进入「更换存储」初始接入页。
    pub(super) fn cloud_sync_change_storage(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync_deploy_leave_wizard();
        self.window_controls.cloud_sync_ui.enter_change_storage();
        self.window_controls.cloud_sync_inputs = None;
        self.cloud_sync.selfhost_error = None;
        cx.notify();
    }

    /// 从运行态「更新凭据」回到对应表单（保留地址字段，密钥留空）。
    pub(super) fn cloud_sync_open_repair(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync_deploy_leave_wizard();
        let Some(connection) = self.cloud_sync.connection.clone() else {
            self.cloud_sync_change_storage(cx);
            return;
        };
        if self
            .window_controls
            .cloud_sync_ui
            .enter_repair(&connection)
            .is_some()
        {
            self.window_controls.cloud_sync_inputs = None;
            self.cloud_sync.selfhost_error = None;
            self.cloud_sync.test_feedback = None;
            cx.notify();
        }
    }

    /// 弹出返回栈上一场景；返回前暂停部署并丢弃旧输入框实体。
    pub(super) fn cloud_sync_go_back(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync_deploy_leave_wizard();
        if self.window_controls.cloud_sync_ui.back() {
            self.window_controls.cloud_sync_inputs = None;
            self.cloud_sync.selfhost_error = None;
            cx.notify();
        }
    }

    /// 展开/收起初始接入页「连接已有自部署服务器」。
    pub(super) fn cloud_sync_toggle_start_expanded(&mut self, cx: &mut Context<Self>) {
        self.window_controls.cloud_sync_ui.start_expanded =
            !self.window_controls.cloud_sync_ui.start_expanded;
        cx.notify();
    }

    // ---------- 表单输入 ----------

    /// 输入框内容变化：写入草稿并使旧测试结果/部署进度失效。
    pub(super) fn cloud_sync_edit_field(&mut self, index: usize, value: String, cx: &mut Context<Self>) {
        let was_running = self.window_controls.cloud_sync_ui.scene == CloudSyncScene::DeployWizard
            && self.window_controls.cloud_sync_ui.deploy.is_running();
        if self.window_controls.cloud_sync_ui.edit_field(index, &value) {
            self.cloud_sync.selfhost_error = None;
            if self.window_controls.cloud_sync_ui.scene == CloudSyncScene::DeployWizard {
                self.cloud_sync_deploy_token_edited(was_running);
            }
            cx.notify();
        }
    }

    /// 切换密钥明文显示。
    pub(super) fn cloud_sync_toggle_secret(&mut self, cx: &mut Context<Self>) {
        if self.window_controls.cloud_sync_ui.toggle_secret() {
            cx.notify();
        }
    }

    // ---------- 测试连接 / 保存 / 配对 ----------

    /// 点击「测试连接」：校验地址、标记测试中并派发对应后台任务。
    pub(super) fn cloud_sync_form_test(&mut self, scene: CloudSyncScene, cx: &mut Context<Self>) {
        let Some(draft) = self.window_controls.cloud_sync_ui.draft(scene) else {
            return;
        };
        if !draft.can_test() || self.window_controls.cloud_sync_ui.pending_save.is_some() {
            return;
        }
        if let Err(error) = validate_server_address(draft.address()) {
            if let Some(draft) = self.window_controls.cloud_sync_ui.draft_mut(scene) {
                draft.fail(error);
            }
            cx.notify();
            return;
        }
        if !self.cloud_sync_available() {
            if let Some(draft) = self.window_controls.cloud_sync_ui.draft_mut(scene) {
                draft.fail("当前没有打开资料库，无法测试连接。");
            }
            cx.notify();
            return;
        }
        let Some(draft) = self.window_controls.cloud_sync_ui.draft_mut(scene) else {
            return;
        };
        if !draft.begin_test() {
            return;
        }
        let fingerprint = draft.fingerprint();
        let address = draft.address().trim().to_string();
        self.cloud_sync.selfhost_error = None;
        match scene {
            CloudSyncScene::SelfHostedKeyForm => {
                // 自部署先探测 /v1/health，成功后再走连接鉴权测试。
                self.window_controls.cloud_sync_ui.health_pending = Some(fingerprint);
                self.cloud_sync_self_hosted_health(address, cx);
            }
            CloudSyncScene::S3Form | CloudSyncScene::WebDavForm => {
                let Some((config, secret)) = self
                    .window_controls
                    .cloud_sync_ui
                    .draft(scene)
                    .and_then(|draft| draft.build_connection())
                else {
                    return;
                };
                self.cloud_sync_test_connection(config, secret, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    /// 测试连接回包：更新当前表单的测试结果或保存失败。
    pub(crate) fn cloud_sync_after_test_result(
        &mut self,
        result: &Result<String, String>,
        _cx: &mut Context<Self>,
    ) {
        let ui = &mut self.window_controls.cloud_sync_ui;
        let pending = ui.pending_save.is_some();
        if let Err(message) = result {
            if pending {
                ui.fail_pending_save(message.clone());
                return;
            }
        }
        if pending {
            return;
        }
        if let Some(draft) = ui.current_draft_mut()
            && draft.is_testing()
            && draft.scene() != CloudSyncScene::SelfHostedPairForm
        {
            draft.apply_test_result(result);
        }
    }

    /// 自部署健康检查回包：成功则继续做连接鉴权测试，失败直接写回表单。
    pub(crate) fn cloud_sync_after_health_result(
        &mut self,
        result: &Result<fullfold_core::sync::HealthInfo, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(fingerprint) = self.window_controls.cloud_sync_ui.health_pending.take() else {
            return;
        };
        let still_waiting = self.window_controls.cloud_sync_ui.scene
            == CloudSyncScene::SelfHostedKeyForm
            && self
                .window_controls
                .cloud_sync_ui
                .draft(CloudSyncScene::SelfHostedKeyForm)
                .is_some_and(|draft| draft.is_testing() && draft.fingerprint() == fingerprint);
        if !still_waiting {
            return;
        }
        if let Err(message) = result {
            if let Some(draft) = self
                .window_controls
                .cloud_sync_ui
                .draft_mut(CloudSyncScene::SelfHostedKeyForm)
            {
                draft.fail(message.clone());
            }
            return;
        }
        let built = self
            .window_controls
            .cloud_sync_ui
            .draft(CloudSyncScene::SelfHostedKeyForm)
            .and_then(|draft| draft.build_connection());
        let Some((config, secret)) = built else {
            return;
        };
        self.cloud_sync_test_connection(config, secret, cx);
    }

    /// 点击「保存并开始同步」：记录基线连接并交给 M3a 保存事务。
    pub(super) fn cloud_sync_form_save(&mut self, scene: CloudSyncScene, cx: &mut Context<Self>) {
        let Some(draft) = self.window_controls.cloud_sync_ui.draft(scene) else {
            return;
        };
        if self.window_controls.cloud_sync_ui.pending_save.is_some() || !draft.can_save() {
            return;
        }
        if !self.cloud_sync_available() {
            if let Some(draft) = self.window_controls.cloud_sync_ui.draft_mut(scene) {
                draft.fail("当前没有打开资料库，无法保存连接。");
            }
            cx.notify();
            return;
        }
        let Some((config, secret)) = draft.build_connection() else {
            return;
        };
        let baseline_connection_id = self.cloud_sync.connection.as_ref().map(|c| c.id().to_string());
        let sync_videos = self.cloud_sync.sync_videos;
        self.window_controls.cloud_sync_ui.pending_save = Some(PendingSave {
            baseline_connection_id,
        });
        self.cloud_sync_save_connection(config, secret, sync_videos, cx);
        cx.notify();
    }

    /// 点击「配对并同步」：校验地址/配对码并派发一次性配对码换取连接密钥。
    pub(super) fn cloud_sync_pair_submit(&mut self, scene: CloudSyncScene, cx: &mut Context<Self>) {
        if scene != CloudSyncScene::SelfHostedPairForm {
            return;
        }
        let Some(draft) = self.window_controls.cloud_sync_ui.draft(scene) else {
            return;
        };
        if self.window_controls.cloud_sync_ui.pending_save.is_some()
            || !draft.complete()
            || draft.is_testing()
        {
            return;
        }
        if let Err(error) = validate_server_address(draft.address()) {
            if let Some(draft) = self.window_controls.cloud_sync_ui.draft_mut(scene) {
                draft.fail(error);
            }
            cx.notify();
            return;
        }
        if !self.cloud_sync_available() {
            if let Some(draft) = self.window_controls.cloud_sync_ui.draft_mut(scene) {
                draft.fail("当前没有打开资料库，无法配对。");
            }
            cx.notify();
            return;
        }
        let Some((url, code)) = draft.pair_inputs() else {
            return;
        };
        let Some(draft) = self.window_controls.cloud_sync_ui.draft_mut(scene) else {
            return;
        };
        if !draft.begin_pair() {
            return;
        }
        let baseline_connection_id = self.cloud_sync.connection.as_ref().map(|c| c.id().to_string());
        self.window_controls.cloud_sync_ui.pending_save = Some(PendingSave {
            baseline_connection_id,
        });
        self.cloud_sync.selfhost_error = None;
        self.cloud_sync_self_hosted_pair(url, code, cx);
        cx.notify();
    }

    /// 配对失败回包：清空等待并把人话错误写回配对表单。
    pub(crate) fn cloud_sync_after_pair_error(
        &mut self,
        message: String,
        _cx: &mut Context<Self>,
    ) {
        self.window_controls.cloud_sync_ui.fail_pair(message);
    }

    // ---------- 快照联动 ----------

    /// 后台快照落地后调整设置页场景（保存成功→运行态；断开→初始接入）。
    pub(crate) fn cloud_sync_after_snapshot(
        &mut self,
        trigger: CloudSyncTrigger,
        cx: &mut Context<Self>,
    ) {
        let connection_id = self.cloud_sync.connection.as_ref().map(|c| c.id().to_string());
        let action = self
            .window_controls
            .cloud_sync_ui
            .on_snapshot_connection(
                connection_id.as_deref(),
                trigger == CloudSyncTrigger::Refresh,
                trigger == CloudSyncTrigger::Disconnect,
            );
        if self.cloud_sync.connected() {
            // 任何快照落地都按真实范围门修正运行态：新连接/稍后设置/全不选回落（fail-closed）
            // 不得误留在运行态；旧库已 Started 保持运行态。
            let scope = self.cloud_sync.scope_view();
            if self
                .window_controls
                .cloud_sync_ui
                .apply_scope_gate(true, &scope)
            {
                let selection = self.cloud_sync.sync_scope;
                self.cloud_sync_request_capacity(selection, cx);
            }
        }
        if matches!(
            action,
            SnapshotUiAction::FinishedSave | SnapshotUiAction::ResetDisconnected
        ) {
            self.window_controls.cloud_sync_inputs = None;
        }
        if action == SnapshotUiAction::FinishedSave {
            self.cloud_sync.test_feedback = None;
            // 所有保存入口（S3 / WebDAV / 密钥 / 配对）统一进入待选范围：查询真实容量/预计上传。
            let selection = self.cloud_sync.sync_scope;
            self.cloud_sync_request_capacity(selection, cx);
        }
        if self.window_controls.cloud_sync_ui.devices_open()
            && self.cloud_sync.pairing_code.is_some()
        {
            self.cloud_sync_spawn_pairing_ticker(cx);
        }
    }

    // ---------- 自部署设备与配对码 ----------

    pub(super) fn cloud_sync_open_devices(&mut self, cx: &mut Context<Self>) {
        if self.window_controls.cloud_sync_ui.open_devices() {
            self.cloud_sync.selfhost_error = None;
            self.cloud_sync_spawn_pairing_ticker(cx);
            cx.notify();
        }
    }

    pub(super) fn cloud_sync_close_devices(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.window_controls.cloud_sync_ui.close_devices() {
            self.cloud_sync.hide_revealed_connection_key();
            if self.window_controls.settings_tab.is_some() {
                self.grid_focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn cloud_sync_generate_pairing_code(&mut self, cx: &mut Context<Self>) {
        if self.window_controls.cloud_sync_ui.pairing_generating {
            return;
        }
        self.window_controls.cloud_sync_ui.pairing_generating = true;
        self.window_controls.cloud_sync_ui.copied_pairing = false;
        self.cloud_sync.selfhost_error = None;
        let serial = self
            .window_controls
            .cloud_sync_ui
            .bump_pairing_generate_serial();
        self.cloud_sync_create_pairing_code(cx);
        // 兜底看门狗：后台 10 秒内未回包（超时/慢网/线程异常）也必须解除「正在生成」并给出可重试人话错误。
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(9_000))
                .await;
            let _ = this.update(cx, |this, cx| {
                let ui = &mut this.window_controls.cloud_sync_ui;
                if !ui.pairing_generating || ui.pairing_generate_serial != serial {
                    return;
                }
                ui.pairing_generating = false;
                ui.bump_pairing_generate_serial();
                this.cloud_sync.selfhost_error =
                    Some("生成配对码超时，请检查网络后重试。".to_string());
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// 生成配对码回包：结束生成态，成功则启动倒计时刷新。
    pub(crate) fn cloud_sync_after_pairing_code(&mut self, ok: bool, cx: &mut Context<Self>) {
        let ui = &mut self.window_controls.cloud_sync_ui;
        ui.pairing_generating = false;
        ui.bump_pairing_generate_serial();
        if ok {
            ui.copied_pairing = false;
            ui.bump_pairing_tick();
        }
        let start = ok && ui.devices_open();
        if start {
            self.cloud_sync_spawn_pairing_ticker(cx);
        }
    }

    pub(super) fn cloud_sync_copy_pairing_code(&mut self, cx: &mut Context<Self>) {
        let now = cloud_now_ms();
        let Some(active) = self.cloud_sync.active_pairing_code(now) else {
            return;
        };
        let code = active.code.clone();
        cx.write_to_clipboard(ClipboardItem::new_string(code));
        self.window_controls.cloud_sync_ui.copied_pairing = true;
        cx.notify();
    }

    pub(super) fn cloud_sync_toggle_reveal_key(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.revealed_connection_key.is_some() {
            self.cloud_sync.hide_revealed_connection_key();
            cx.notify();
        } else {
            if !self.cloud_sync_available() {
                self.cloud_sync.selfhost_error =
                    Some("当前没有打开资料库，无法读取连接密钥。".to_string());
                cx.notify();
                return;
            }
            self.window_controls.cloud_sync_ui.copied_key = false;
            self.cloud_sync_reveal_connection_key(cx);
        }
    }

    pub(super) fn cloud_sync_copy_connection_key(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self
            .cloud_sync
            .revealed_connection_key
            .as_ref()
            .map(|key| key.as_str().to_string())
        {
            cx.write_to_clipboard(ClipboardItem::new_string(key));
            self.cloud_sync.hide_revealed_connection_key();
            self.window_controls.cloud_sync_ui.copied_key = true;
            cx.notify();
            return;
        }
        if !self.cloud_sync_available() {
            self.cloud_sync.selfhost_error =
                Some("当前没有打开资料库，无法读取连接密钥。".to_string());
            cx.notify();
            return;
        }
        self.window_controls.cloud_sync_ui.copied_key = false;
        self.window_controls.cloud_sync_ui.copy_key_after_reveal = true;
        self.cloud_sync_reveal_connection_key(cx);
    }

    /// 显式揭示连接密钥回包：若用户点的是「复制」，拿到明文后立即复制并隐藏。
    pub(crate) fn cloud_sync_after_reveal_key(&mut self, ok: bool, cx: &mut Context<Self>) {
        let copy_now =
            std::mem::take(&mut self.window_controls.cloud_sync_ui.copy_key_after_reveal);
        if !self.window_controls.cloud_sync_ui.devices_open() {
            // 弹层已关闭：不把明文留在任何界面状态里。
            self.cloud_sync.hide_revealed_connection_key();
            return;
        }
        if !ok || !copy_now {
            return;
        }
        if let Some(key) = self
            .cloud_sync
            .revealed_connection_key
            .as_ref()
            .map(|key| key.as_str().to_string())
        {
            cx.write_to_clipboard(ClipboardItem::new_string(key));
            self.window_controls.cloud_sync_ui.copied_key = true;
        }
        self.cloud_sync.hide_revealed_connection_key();
    }

    /// 配对码倒计时刷新（每 500ms 一次，过期后停止；关闭弹层/重新生成使旧回调失效）。
    fn cloud_sync_spawn_pairing_ticker(&mut self, cx: &mut Context<Self>) {
        let generation = self.window_controls.cloud_sync_ui.bump_pairing_tick();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let keep = this.update(cx, |this, cx| {
                    let ui = &mut this.window_controls.cloud_sync_ui;
                    if ui.pairing_tick_generation != generation || !ui.devices_open() {
                        return false;
                    }
                    let now = cloud_now_ms();
                    let still_active = this
                        .cloud_sync
                        .pairing_code
                        .as_ref()
                        .is_some_and(|view| now < view.expires_at_ms.saturating_add(1_000));
                    cx.notify();
                    still_active
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    // ---------- 部署向导 ----------

    pub(super) fn cloud_sync_deploy_start_or_resume(&mut self, cx: &mut Context<Self>) {
        if self.window_controls.cloud_sync_ui.scene != CloudSyncScene::DeployWizard {
            return;
        }
        let Some(token) = self
            .window_controls
            .cloud_sync_ui
            .draft(CloudSyncScene::DeployWizard)
            .map(|draft| draft.address().trim().to_string())
        else {
            return;
        };
        let deploy = &self.window_controls.cloud_sync_ui.deploy;
        if deploy.is_running() || (token.is_empty() && !deploy.has_pending_save) {
            return;
        }
        if !self.cloud_sync_available() {
            self.window_controls
                .cloud_sync_ui
                .deploy
                .fail("当前没有打开资料库，无法开始部署。");
            self.window_controls.cloud_sync_ui.bump_deploy_tick();
            cx.notify();
            return;
        }
        let resume = self.window_controls.cloud_sync_ui.deploy.should_resume();
        self.window_controls.cloud_sync_ui.deploy.start();
        self.cloud_sync_spawn_deploy_ticker(cx);
        if resume {
            self.cloud_sync_resume_deploy(token, cx);
        } else {
            self.cloud_sync_start_deploy(token, cx);
        }
        cx.notify();
    }

    /// 部署期间本地计时刷新（200ms 一次；真实步骤与完成由后台消息驱动，不设时间上限）。
    fn cloud_sync_spawn_deploy_ticker(&mut self, cx: &mut Context<Self>) {
        let generation = self.window_controls.cloud_sync_ui.bump_deploy_tick();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let keep = this.update(cx, |this, cx| {
                    let ui = &mut this.window_controls.cloud_sync_ui;
                    if ui.deploy_tick_generation != generation
                        || ui.scene != CloudSyncScene::DeployWizard
                        || !ui.deploy.is_running()
                    {
                        return false;
                    }
                    ui.deploy.tick(0.2);
                    cx.notify();
                    true
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    // ---------- 断开确认 ----------

    pub(super) fn cloud_sync_request_disconnect(&mut self, cx: &mut Context<Self>) {
        self.window_controls.cloud_sync_ui.open_disconnect_confirm();
        cx.notify();
    }

    pub(super) fn cloud_sync_cancel_disconnect(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.window_controls.cloud_sync_ui.close_disconnect_confirm();
        if self.window_controls.settings_tab.is_some() {
            self.grid_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn cloud_sync_confirm_disconnect(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync_deploy_leave_wizard();
        self.window_controls.cloud_sync_ui.close_disconnect_confirm();
        self.window_controls.cloud_sync_ui.reset_for_entry(false);
        self.window_controls.cloud_sync_inputs = None;
        self.cloud_sync.selfhost_error = None;
        self.cloud_sync.hide_revealed_connection_key();
        self.cloud_sync_disconnect(cx);
        cx.notify();
    }

    // ---------- 30 天版本历史（M3c 共享弹窗入口） ----------

    /// 打开 30 天版本历史弹窗并发起一次历史读取；设置页与阅读器页头共用。
    pub(crate) fn open_cloud_version_history(&mut self, cx: &mut Context<Self>) {
        let article = self.clip_reader.as_ref().and_then(|clip| {
            let is_article = clip
                .item
                .as_ref()
                .map(|item| item.kind == fullfold_core::ItemKind::Article)
                .unwrap_or(false);
            is_article.then(|| {
                (
                    clip.id.clone(),
                    clip.item
                        .as_ref()
                        .map(|item| item.title.clone())
                        .filter(|title| !title.trim().is_empty()),
                )
            })
        });
        let from_settings = self.window_controls.settings_tab.is_some();
        self.cloud_sync.history_open = true;
        self.cloud_sync.history_return_reader = !from_settings && self.clip_reader.is_some();
        self.cloud_sync.history_focus = crate::state::cloud_sync::CloudHistoryFocus::Close;
        self.cloud_sync.history_focus_pending = true;
        self.cloud_sync.history_error = None;
        self.cloud_sync.history_action_error = None;
        self.cloud_sync.history_action_message = None;
        self.cloud_sync.history_selected = None;
        self.cloud_sync.history_previews.clear();
        self.cloud_sync.history_select_current_pending = false;
        if let Some((item_id, title)) = article {
            self.cloud_sync.history_article_dir = Some(item_id.clone());
            self.cloud_sync.history_article_title = title;
            self.cloud_sync.history_article_id = Some(item_id);
        } else {
            self.cloud_sync.history_article_dir = None;
            self.cloud_sync.history_article_title = None;
            self.cloud_sync.history_article_id = None;
        }
        self.window_controls.cloud_sync_ui.history_open = true;
        if self.cloud_sync_available() {
            self.cloud_sync_request_history(true, cx);
        } else {
            self.cloud_sync.history_error =
                Some("当前没有打开资料库，无法读取版本历史。".to_string());
        }
        cx.notify();
    }

    /// 关闭版本历史弹窗：清理弹窗状态并把焦点还给来源入口。
    pub(crate) fn cloud_sync_close_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.cloud_sync.history_open && !self.window_controls.cloud_sync_ui.history_open {
            return;
        }
        let to_reader = self.cloud_sync.history_return_reader;
        let from_settings = self.window_controls.settings_tab.is_some();
        self.cloud_sync.history_open = false;
        self.cloud_sync.history_focus_pending = false;
        self.cloud_sync.history_return_reader = false;
        self.cloud_sync.history_action_error = None;
        self.cloud_sync.history_action_message = None;
        self.cloud_sync.history_previews.clear();
        self.window_controls.cloud_sync_ui.history_open = false;
        if to_reader && self.clip_reader.is_some() {
            self.cloud_history_reader_focus.focus(window, cx);
        } else if from_settings {
            self.cloud_history_settings_focus.focus(window, cx);
        } else {
            self.grid_focus.focus(window, cx);
        }
        cx.notify();
    }

    // ---------- 运行态开关与快捷操作 ----------

    pub(super) fn cloud_sync_toggle_auto(&mut self, cx: &mut Context<Self>) {
        let next = !self.cloud_sync.enabled;
        let sync_videos = self.cloud_sync.sync_videos;
        self.cloud_sync_set_options(next, false, sync_videos, cx);
    }

    pub(super) fn cloud_sync_toggle_pause(&mut self, cx: &mut Context<Self>) {
        let enabled = self.cloud_sync.enabled;
        let next_paused = !self.cloud_sync.paused;
        let sync_videos = self.cloud_sync.sync_videos;
        self.cloud_sync_set_options(enabled, next_paused, sync_videos, cx);
    }

    pub(super) fn cloud_sync_toggle_videos(&mut self, cx: &mut Context<Self>) {
        let enabled = self.cloud_sync.enabled;
        let paused = self.cloud_sync.paused;
        let next = !self.cloud_sync.sync_videos;
        self.cloud_sync_set_options(enabled, paused, next, cx);
    }

    pub(super) fn cloud_sync_view_conflict(&mut self, cx: &mut Context<Self>) {
        self.show_notice("请在阅读器中查看并处理离线冲突".to_string());
        cx.notify();
    }
}
