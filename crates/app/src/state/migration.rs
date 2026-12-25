//! 图库迁移与整库导出共享状态机（弹窗与设置页共用同一份状态与逻辑）。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 迁移方向：导入素材（文件夹 / Eagle）或导出整库。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MigrationMode {
    Import,
    Export,
}

/// 独立弹窗标题：导入素材与导出整库各有专属标题，绝不出现合并标题。
pub(crate) fn modal_title(mode: MigrationMode) -> &'static str {
    match mode {
        MigrationMode::Import => crate::i18n::t("导入素材"),
        MigrationMode::Export => crate::i18n::t("导出整库"),
    }
}

/// 独立弹窗副标题：与当前模式一一对应的说明。
pub(crate) fn modal_subtitle(mode: MigrationMode) -> &'static str {
    match mode {
        MigrationMode::Import => crate::i18n::t("从文件夹或 Eagle 导入"),
        MigrationMode::Export => crate::i18n::t("原始文件 + 可读 Markdown，整库带走"),
    }
}

/// 弹窗内是否还有「导入素材 / 导出整库」切换分段：拆分为独立弹窗后恒为 false。
pub(crate) const fn dialog_has_mode_switch() -> bool {
    false
}

/// 导入来源：多层文件夹或 Eagle `.library`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MigrationSource {
    Folder,
    Eagle,
}

impl MigrationSource {
    /// 进度条 / 无障碍用的短标签（Eagle 来源绝不显示 `.library` 后缀）。
    pub(crate) fn label(self) -> &'static str {
        match self {
            MigrationSource::Folder => "文件夹",
            MigrationSource::Eagle => "Eagle",
        }
    }
}

/// 当前所处流程阶段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MigrationStage {
    Setup,
    Scanning,
    Ready,
    Running,
    Done,
}

/// 一条温和跳过 / 失败的问题明细（不含本机绝对路径）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MigrationIssueView {
    pub name: String,
    pub reason: String,
}

/// 预检摘要（文件夹 / Eagle / 导出共用）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationScanView {
    pub folders: Vec<(String, usize)>,
    pub media_files: usize,
    pub total_bytes: u64,
    pub estimated_files: usize,
    pub estimated_duplicates: usize,
    pub skipped_files: usize,
    pub skipped_deleted: usize,
    pub library_name: Option<String>,
    pub issues: Vec<MigrationIssueView>,
    pub free_bytes: Option<u64>,
    pub required_bytes: u64,
    pub insufficient_space: bool,
}

/// 后台进度快照。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationProgressView {
    pub phase: String,
    pub done: usize,
    pub total: usize,
    pub current: String,
    pub imported: usize,
    pub skipped_duplicates: usize,
    pub failed: usize,
    pub canceling: bool,
}

/// 最终结果汇总（导入 / 导出共用）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationResultView {
    pub imported: usize,
    pub skipped_duplicates: usize,
    pub skipped_unsupported: usize,
    pub failed: usize,
    pub skipped_deleted: usize,
    pub folders_created: usize,
    pub issues: Vec<MigrationIssueView>,
    pub canceled: bool,
    pub result_dir: PathBuf,
    pub elapsed_ms: u64,
    pub files: usize,
    pub bytes: u64,
    pub markdown_files: usize,
    pub checksums_written: bool,
    pub zip_path: Option<PathBuf>,
}

/// 可由键盘焦点触发 / 点击执行的原子界面动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MigrationAction {
    Close,
    SourceFolder,
    SourceEagle,
    PickPath,
    TogglePreserveFolders,
    ToggleSkipDuplicates,
    ToggleMarkdown,
    ToggleRedact,
    ToggleZip,
    Primary,
    Cancel,
    ToggleIssues,
    RevealResult,
    Again,
}

/// 按键处理结论：由调用方执行真实副作用（打开系统选择器、发送后台任务、关闭弹窗等）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MigrationKeyOutcome {
    None,
    Consumed,
    Close,
    Cancel,
    Trigger(MigrationAction),
}

/// 共享迁移 / 导出状态。
pub(crate) struct MigrationState {
    pub open: bool,
    pub mode: MigrationMode,
    pub source: MigrationSource,
    pub stage: MigrationStage,
    pub source_path: Option<PathBuf>,
    pub dest_path: Option<PathBuf>,
    pub preserve_folders: bool,
    pub skip_duplicates: bool,
    pub markdown: bool,
    pub redact: bool,
    pub zip: bool,
    pub scan: Option<MigrationScanView>,
    pub progress: Option<MigrationProgressView>,
    pub result: Option<MigrationResultView>,
    pub error: Option<String>,
    pub issues_expanded: bool,
    pub focus_index: usize,
    /// 最近一次请求号：迟到回包据此丢弃。
    pub request_id: u64,
    /// 发起任务时的资料库代次（切库后迟到回包丢弃）。
    pub library_gen: u64,
    pub scanning: bool,
    pub running: bool,
    pub cancel_requested: bool,
    pub cancel_flag: Option<Arc<AtomicBool>>,
    pub ribbon_open: bool,
    pub ribbon_locked: bool,
    pub ribbon_leave_seq: u64,
    pub ribbon_x: [crate::motion::Tween; 2],
    pub ribbon_w: crate::motion::Tween,
}

impl Default for MigrationState {
    fn default() -> Self {
        Self::new()
    }
}

impl MigrationState {
    pub(crate) fn new() -> Self {
        let (w, xs) = migration_ribbon_layout(false);
        Self {
            open: false,
            mode: MigrationMode::Import,
            source: MigrationSource::Folder,
            stage: MigrationStage::Setup,
            source_path: None,
            dest_path: None,
            preserve_folders: true,
            skip_duplicates: true,
            markdown: true,
            redact: true,
            zip: false,
            scan: None,
            progress: None,
            result: None,
            error: None,
            issues_expanded: false,
            focus_index: 0,
            request_id: 0,
            library_gen: 0,
            scanning: false,
            running: false,
            cancel_requested: false,
            cancel_flag: None,
            ribbon_open: false,
            ribbon_locked: false,
            ribbon_leave_seq: 0,
            ribbon_x: xs.map(crate::motion::Tween::new),
            ribbon_w: crate::motion::Tween::new(w),
        }
    }

    /// 打开当前方向的独立弹窗（默认保留同方向既有路径与选项设置）。
    pub(crate) fn open_modal(&mut self, mode: MigrationMode, library_gen: u64) {
        // 同一图库、同一方向重新打开时保留上一轮预检 / 结果（设置页「最近任务 → 打开」不清空）。
        if !self.scanning
            && !self.running
            && (mode != self.mode || library_gen != self.library_gen)
        {
            self.reset_run();
        }
        self.open = true;
        self.library_gen = library_gen;
        self.mode = mode;
        self.clamp_focus();
    }

    pub(crate) fn set_source(&mut self, source: MigrationSource) {
        if self.scanning || self.running {
            return;
        }
        if self.source != source {
            self.source = source;
            self.reset_run();
            self.source_path = None;
        }
        self.clamp_focus();
    }

    fn reset_run(&mut self) {
        self.stage = MigrationStage::Setup;
        self.scan = None;
        self.progress = None;
        self.result = None;
        self.error = None;
        self.issues_expanded = false;
        self.scanning = false;
        self.running = false;
        self.cancel_requested = false;
        self.cancel_flag = None;
        self.focus_index = 0;
    }

    pub(crate) fn set_source_path(&mut self, path: Option<PathBuf>) {
        self.source_path = path.filter(|p| !p.as_os_str().is_empty());
        if self.mode == MigrationMode::Import {
            self.reset_run();
        }
    }

    pub(crate) fn set_dest_path(&mut self, path: Option<PathBuf>) {
        self.dest_path = path.filter(|p| !p.as_os_str().is_empty());
        if self.mode == MigrationMode::Export {
            self.reset_run();
        }
    }

    pub(crate) fn current_path(&self) -> Option<&PathBuf> {
        match self.mode {
            MigrationMode::Import => self.source_path.as_ref(),
            MigrationMode::Export => self.dest_path.as_ref(),
        }
    }

    pub(crate) fn can_pick(&self) -> bool {
        !self.scanning && !self.running
    }

    pub(crate) fn can_close(&self) -> bool {
        !self.scanning && !self.running
    }

    pub(crate) fn begin_scan(&mut self, request_id: u64, cancel: Arc<AtomicBool>) {
        self.request_id = request_id;
        self.scanning = true;
        self.running = false;
        self.stage = MigrationStage::Scanning;
        self.scan = None;
        self.result = None;
        self.progress = None;
        self.error = None;
        self.issues_expanded = false;
        self.cancel_requested = false;
        self.cancel_flag = Some(cancel);
    }

    /// 取消当前扫描或任务（仅置旗标；状态在收到取消回包后收敛）。
    pub(crate) fn request_cancel(&mut self) -> bool {
        if !(self.scanning || self.running) {
            return false;
        }
        self.cancel_requested = true;
        if let Some(flag) = &self.cancel_flag {
            flag.store(true, Ordering::Relaxed);
        }
        if let Some(progress) = &mut self.progress {
            progress.canceling = true;
        }
        true
    }

    pub(crate) fn apply_scan(&mut self, request_id: u64, scan: MigrationScanView) {
        if request_id != self.request_id {
            return;
        }
        self.scanning = false;
        self.cancel_flag = None;
        self.cancel_requested = false;
        self.scan = Some(scan);
        self.stage = MigrationStage::Ready;
        self.error = None;
        self.clamp_focus();
    }

    pub(crate) fn apply_scan_failed(&mut self, request_id: u64, error: String) {
        if request_id != self.request_id {
            return;
        }
        self.scanning = false;
        self.cancel_flag = None;
        self.cancel_requested = false;
        self.error = Some(error);
        self.stage = MigrationStage::Setup;
        self.clamp_focus();
    }

    pub(crate) fn begin_run(&mut self, request_id: u64, cancel: Arc<AtomicBool>) {
        self.request_id = request_id;
        self.running = true;
        self.scanning = false;
        self.stage = MigrationStage::Running;
        self.result = None;
        self.error = None;
        self.issues_expanded = false;
        self.cancel_requested = false;
        self.cancel_flag = Some(cancel);
        let total = self.scan.as_ref().map(|s| self.media_files_for_progress(s)).unwrap_or(0);
        self.progress = Some(MigrationProgressView {
            phase: "scanning".to_string(),
            total,
            ..Default::default()
        });
        self.clamp_focus();
    }

    fn media_files_for_progress(&self, scan: &MigrationScanView) -> usize {
        if self.mode == MigrationMode::Export {
            // 导出概览按活跃条目数走；文件数量在结果中回报。
            scan.media_files
        } else {
            scan.media_files
        }
    }

    pub(crate) fn apply_progress(&mut self, request_id: u64, progress: MigrationProgressView) {
        if request_id != self.request_id || !self.running {
            return;
        }
        if progress.canceling {
            self.cancel_requested = true;
        }
        self.progress = Some(progress);
    }

    pub(crate) fn apply_result(&mut self, request_id: u64, result: MigrationResultView) {
        if request_id != self.request_id {
            return;
        }
        self.running = false;
        self.scanning = false;
        self.cancel_flag = None;
        self.cancel_requested = false;
        self.progress = None;
        self.result = Some(result);
        self.stage = MigrationStage::Done;
        self.error = None;
        self.clamp_focus();
    }

    pub(crate) fn apply_run_failed(&mut self, request_id: u64, error: String) {
        if request_id != self.request_id {
            return;
        }
        self.running = false;
        self.scanning = false;
        self.cancel_flag = None;
        self.cancel_requested = false;
        self.progress = None;
        self.error = Some(error);
        self.stage = if self.scan.is_some() {
            MigrationStage::Ready
        } else {
            MigrationStage::Setup
        };
        self.clamp_focus();
    }

    /// 选项变化导致既有预检结果作废（未运行时可回到初始步骤）。
    pub(crate) fn invalidate_scan(&mut self) {
        if self.scanning || self.running {
            return;
        }
        self.scan = None;
        self.progress = None;
        self.result = None;
        self.error = None;
        self.stage = MigrationStage::Setup;
        self.issues_expanded = false;
        self.clamp_focus();
    }

    /// 丢弃切库前发出的在途请求：迟到回包不得改写新图库的界面。
    pub(crate) fn invalidate_library(&mut self, library_gen: u64) {
        self.library_gen = library_gen;
        self.request_id = self.request_id.wrapping_add(1);
        if let Some(flag) = &self.cancel_flag {
            flag.store(true, Ordering::Relaxed);
        }
        if self.scanning || self.running {
            self.reset_run();
        }
    }

    /// 预检不拦截磁盘不足时才能开始。导出始终允许；导入受空间拦截。
    pub(crate) fn primary_enabled(&self) -> bool {
        if self.scanning || self.running {
            return false;
        }
        let Some(scan) = &self.scan else {
            return false;
        };
        match self.mode {
            MigrationMode::Import => {
                !scan.insufficient_space && self.source_path.is_some() && scan.media_files > 0
            }
            MigrationMode::Export => !scan.insufficient_space && self.dest_path.is_some(),
        }
    }

    /// 当前焦点链内的全部可操作项（Tab 只在层内循环，不穿透后台）。
    pub(crate) fn focus_actions(&self) -> Vec<MigrationAction> {
        if !self.open {
            return Vec::new();
        }
        match self.stage {
            MigrationStage::Scanning | MigrationStage::Running => vec![MigrationAction::Cancel],
            MigrationStage::Done => {
                let mut actions = Vec::new();
                if self
                    .result
                    .as_ref()
                    .is_some_and(|r| !r.result_dir.as_os_str().is_empty())
                {
                    actions.push(MigrationAction::RevealResult);
                }
                if self.result.as_ref().is_some_and(|r| !r.issues.is_empty()) {
                    actions.push(MigrationAction::ToggleIssues);
                }
                actions.push(MigrationAction::Again);
                actions.push(MigrationAction::Close);
                actions
            }
            MigrationStage::Setup | MigrationStage::Ready => {
                let mut actions = Vec::new();
                if self.mode == MigrationMode::Import {
                    actions.push(MigrationAction::SourceFolder);
                    actions.push(MigrationAction::SourceEagle);
                }
                actions.push(MigrationAction::PickPath);
                match self.mode {
                    MigrationMode::Import => {
                        actions.push(MigrationAction::TogglePreserveFolders);
                        actions.push(MigrationAction::ToggleSkipDuplicates);
                    }
                    MigrationMode::Export => {
                        actions.push(MigrationAction::ToggleMarkdown);
                        actions.push(MigrationAction::ToggleRedact);
                        actions.push(MigrationAction::ToggleZip);
                    }
                }
                if self.stage == MigrationStage::Ready || self.scan.is_some() {
                    actions.push(MigrationAction::Primary);
                }
                actions.push(MigrationAction::Close);
                actions
            }
        }
    }

    pub(crate) fn clamp_focus(&mut self) {
        let len = self.focus_actions().len();
        if len == 0 {
            self.focus_index = 0;
        } else if self.focus_index >= len {
            self.focus_index = len - 1;
        }
    }

    pub(crate) fn focused_action(&self) -> Option<MigrationAction> {
        let actions = self.focus_actions();
        actions.get(self.focus_index).copied()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn focus_action(&mut self, action: MigrationAction) -> bool {
        let actions = self.focus_actions();
        if let Some(index) = actions.iter().position(|a| *a == action) {
            self.focus_index = index;
            true
        } else {
            false
        }
    }

    pub(crate) fn step_focus(&mut self, backwards: bool) {
        let len = self.focus_actions().len();
        if len == 0 {
            return;
        }
        let current = self.focus_index.min(len - 1);
        self.focus_index = if backwards {
            (current + len - 1) % len
        } else {
            (current + 1) % len
        };
    }

    /// 模态按键裁决：Esc 先取消运行中任务或关闭；Tab 在层内循环；Enter/Space 触发焦点动作。
    pub(crate) fn handle_key(&mut self, key: &str, shift: bool) -> MigrationKeyOutcome {
        if !self.open {
            return MigrationKeyOutcome::None;
        }
        match key {
            "escape" => {
                if self.scanning || self.running {
                    self.request_cancel();
                    MigrationKeyOutcome::Cancel
                } else {
                    MigrationKeyOutcome::Close
                }
            }
            "tab" => {
                self.step_focus(shift);
                MigrationKeyOutcome::Consumed
            }
            "enter" | "return" | "space" => match self.focused_action() {
                Some(action) => MigrationKeyOutcome::Trigger(action),
                None => MigrationKeyOutcome::Consumed,
            },
            _ => MigrationKeyOutcome::Consumed,
        }
    }
}

/// 来源切换轨布局：静置时两枚 36px 图标部分叠压，悬停展开 7px 间隙，选中后折叠收回。
pub(crate) const MIGRATION_RIBBON_TILE: f32 = 36.0;
pub(crate) const MIGRATION_RIBBON_GAP: f32 = 7.0;

pub(crate) fn migration_ribbon_layout(expanded: bool) -> (f32, [f32; 2]) {
    let step = if expanded {
        MIGRATION_RIBBON_TILE + MIGRATION_RIBBON_GAP
    } else {
        MIGRATION_RIBBON_TILE * 0.75
    };
    (MIGRATION_RIBBON_TILE + step, [0.0, step])
}

impl MigrationState {
    pub(crate) fn retarget_ribbon(&mut self, reduce_motion: bool, now: web_time::Instant) {
        let expanded = self.ribbon_open && !self.ribbon_locked;
        let (w, xs) = migration_ribbon_layout(expanded);
        if reduce_motion {
            self.ribbon_w.jump(w);
            for (tw, x) in self.ribbon_x.iter_mut().zip(xs) {
                tw.jump(x);
            }
        } else {
            use crate::motion::{Curve, EXPORT_RIBBON_SLIDE_MS};
            self.ribbon_w
                .retarget(w, EXPORT_RIBBON_SLIDE_MS, Curve::ExportRibbon, now);
            for (tw, x) in self.ribbon_x.iter_mut().zip(xs) {
                tw.retarget(x, EXPORT_RIBBON_SLIDE_MS, Curve::ExportRibbon, now);
            }
        }
    }
}
