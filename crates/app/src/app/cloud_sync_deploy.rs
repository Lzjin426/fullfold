//! 云同步一键自部署界面接线（M4b2b-app）：派发真实部署任务、暂停/续跑/令牌清理、
//! 检查点恢复与成功切运行态。令牌只在内存与后台任务间流转，绝不进入 UI 草稿之外的状态。

use crate::bg::cloud_sync_msgs::{CloudSyncJob, CloudSyncMsg};
use crate::state::cloud_sync::{
    CloudSyncScene, DeployProgress,
};
use crate::*;

impl AppView {
    /// 启动一键自部署（重新/首次部署；后台按库外检查点幂等续跑）。
    pub(crate) fn cloud_sync_start_deploy(&mut self, token: String, cx: &mut Context<Self>) {
        let Some(target) = self.cloud_sync_target() else {
            return;
        };
        self.cloud_sync.note_deploy_started();
        self.bg
            .send(Job::CloudSync(CloudSyncJob::CloudSyncDeployStart {
                target,
                token,
                api_base_override: None,
                previous_checkpoint: None,
            }));
        cx.notify();
    }

    /// 继续暂停/中断后的部署（同会话沿用内存令牌，重启后要求重新输入令牌；
    /// 空令牌仅在存在待保存结果时允许，后台只重跑连接保存事务）。
    pub(crate) fn cloud_sync_resume_deploy(&mut self, token: String, cx: &mut Context<Self>) {
        let Some(target) = self.cloud_sync_target() else {
            return;
        };
        let token = token.trim().to_string();
        self.cloud_sync.note_deploy_started();
        self.bg
            .send(Job::CloudSync(CloudSyncJob::CloudSyncDeployResume {
                target,
                token: (!token.is_empty()).then_some(token),
                api_base_override: None,
            }));
        cx.notify();
    }

    /// 读取库外部署检查点并恢复向导可续跑态（启动/打开库/进入设置时调用）。
    pub(crate) fn cloud_sync_deploy_load(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.cloud_sync_target() {
            self.bg
                .send(Job::CloudSync(CloudSyncJob::CloudSyncDeployLoad { target }));
            cx.notify();
        }
    }

    /// 离开向导页（返回/切页/关闭设置）：暂停在飞部署并清除后台内存令牌（草稿随页面关闭释放）。
    pub(crate) fn cloud_sync_deploy_leave_wizard(&mut self) {
        if self.window_controls.cloud_sync_ui.scene != CloudSyncScene::DeployWizard {
            return;
        }
        let running = self.window_controls.cloud_sync_ui.deploy.is_running();
        if running {
            self.window_controls.cloud_sync_ui.deploy.pause();
            self.window_controls.cloud_sync_ui.bump_deploy_tick();
        }
        if let Some(target) = self.cloud_sync_target() {
            if running {
                self.bg
                    .send(Job::CloudSync(CloudSyncJob::CloudSyncDeployPause {
                        target: target.clone(),
                    }));
            }
            self.bg
                .send(Job::CloudSync(CloudSyncJob::CloudSyncDeployClearToken {
                    target,
                }));
        }
    }

    /// 部署完成切运行态后在既有串行后台队列派发一次首次全量同步（尊重启用/暂停，
    /// 不阻塞 UI；连接快照未到时保留待派发，由快照到达后补派；重复完成回包不双发）。
    pub(crate) fn cloud_sync_dispatch_after_deploy(&mut self, cx: &mut Context<Self>) -> bool {
        self.cloud_sync.note_deploy_finished();
        self.cloud_sync_flush_deploy_sync(cx)
    }

    /// 待派发的部署后首次全量同步：能认领时派发一次 `force_full`，否则保留/放弃。
    pub(crate) fn cloud_sync_flush_deploy_sync(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.cloud_sync.has_pending_deploy_sync() {
            return false;
        }
        let Some(target) = self.cloud_sync_target() else {
            return false;
        };
        let generation = target.library_gen;
        let foreground = self.cloud_sync.foreground;
        let pending_local_change = self.cloud_sync.pending_local_change;
        if !self.cloud_sync.try_claim_deploy_full_sync(generation) {
            cx.notify();
            return false;
        }
        self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncAutoTick {
            target,
            foreground,
            pending_local_change,
            force_full: true,
        }));
        cx.notify();
        true
    }

    /// 令牌输入框内容变化：清除后台内存令牌；运行中同时取消旧部署（静默、保留检查点）。
    pub(crate) fn cloud_sync_deploy_token_edited(&mut self, was_running: bool) {
        if let Some(target) = self.cloud_sync_target() {
            if was_running {
                self.bg
                    .send(Job::CloudSync(CloudSyncJob::CloudSyncDeployCancel {
                        target: target.clone(),
                    }));
            }
            self.bg
                .send(Job::CloudSync(CloudSyncJob::CloudSyncDeployClearToken {
                    target,
                }));
        }
    }

    /// 退出前清除界面侧部署令牌与进度（后台 `CloudSyncStop` 会取消部署并清理内存令牌）。
    pub(crate) fn cloud_sync_deploy_on_exit(&mut self) {
        if let Some(draft) = self
            .window_controls
            .cloud_sync_ui
            .draft_mut(CloudSyncScene::DeployWizard)
        {
            draft.set_field(0, "");
        }
        self.window_controls.cloud_sync_ui.deploy = DeployProgress::default();
        self.window_controls.cloud_sync_ui.bump_deploy_tick();
    }

    /// 部署后台回包落地（按库代次过滤；只有 Finished(Ok) 才切换到运行态）。
    pub(crate) fn handle_deploy_cloud_sync_message(
        &mut self,
        msg: CloudSyncMsg,
        cx: &mut Context<Self>,
    ) {
        match msg {
            CloudSyncMsg::CloudSyncDeployProgress {
                library_gen,
                step,
                detail,
                elapsed_secs,
                ..
            } => {
                if !self.cloud_sync.is_current_library(library_gen) {
                    return;
                }
                self.window_controls
                    .cloud_sync_ui
                    .deploy
                    .apply_progress(step, elapsed_secs, detail);
                cx.notify();
            }
            CloudSyncMsg::CloudSyncDeployPaused { library_gen } => {
                if !self.cloud_sync.is_current_library(library_gen) {
                    return;
                }
                let ui = &mut self.window_controls.cloud_sync_ui;
                ui.deploy.apply_paused();
                ui.bump_deploy_tick();
                cx.notify();
            }
            CloudSyncMsg::CloudSyncDeployFinished {
                library_gen,
                result,
                has_checkpoint,
                pending_save,
            } => {
                if !self.cloud_sync.is_current_library(library_gen) {
                    return;
                }
                match result {
                    Ok(_info) => {
                        // 快照已先一步落地；清空表单/部署态并进入首次选择页。
                        self.window_controls.cloud_sync_ui.finish_save();
                        self.window_controls.cloud_sync_inputs = None;
                        self.cloud_sync.test_feedback = None;
                        self.cloud_sync.selfhost_error = None;
                        if self.cloud_sync.connection.is_none() {
                            self.cloud_sync_refresh(cx);
                        }
                        // 部署完成保存连接后进入待选范围：立即查询真实容量/预计上传，
                        // 否则选择页/运行态容量永久停在「正在统计…」。
                        let selection = self.cloud_sync.sync_scope;
                        self.cloud_sync_request_capacity(selection, cx);
                        // 连接已落盘：留在待选门内（未明确开始前底层零上传）。
                        self.cloud_sync_dispatch_after_deploy(cx);
                    }
                    Err(message) => {
                        let ui = &mut self.window_controls.cloud_sync_ui;
                        ui.deploy.apply_finished_error_status(
                            message,
                            has_checkpoint,
                            pending_save,
                        );
                        ui.bump_deploy_tick();
                    }
                }
                cx.notify();
            }
            CloudSyncMsg::CloudSyncDeployCheckpoint {
                library_gen,
                checkpoint,
                pending_save,
            } => {
                if !self.cloud_sync.is_current_library(library_gen) {
                    return;
                }
                self.window_controls
                    .cloud_sync_ui
                    .deploy
                    .apply_checkpoint_status(checkpoint.as_ref(), pending_save);
                cx.notify();
            }
            _ => {}
        }
    }
}
