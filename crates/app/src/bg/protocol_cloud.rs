//! 云同步后台 Job 载荷：独立于 `protocol.rs`，避免主协议文件继续膨胀。

use std::path::PathBuf;

use fullfold_core::{CloudSyncAction, CloudSyncTarget, ItemId};

#[derive(Debug, Clone)]
pub enum CloudJob {
    /// 读取本地同步状态。
    Status {
        request_id: u64,
        library_stamp: String,
    },
    /// 只读连接测试（不写远端、不开启自动同步）。
    Test {
        request_id: u64,
        library_stamp: String,
        target: CloudSyncTarget,
    },
    /// 只读检查目标目录/云端库头与本机图库摘要。
    Inspect {
        request_id: u64,
        library_stamp: String,
        target: CloudSyncTarget,
    },
    /// 只读列出服务地址/所选存储桶（或明确范围）下一层的可用云端图库。
    ListLibraries {
        request_id: u64,
        library_stamp: String,
        target: CloudSyncTarget,
        scope: String,
    },
    /// 取消指定图库与请求号的只读列表（用于编辑表单、返回或切换连接）。
    CancelLibraryList { library_stamp: String, request_id: u64 },
    /// 只读扫描当前本机图库的云同步摘要（不联网）。
    LocalSummary {
        request_id: u64,
        library_stamp: String,
    },
    /// 读取有限条待上传/被隔离条目。
    Pending {
        request_id: u64,
        library_stamp: String,
        limit: usize,
    },
    /// 非空库合并：在指定位置新建暂存合并库、下载云端并生成预览（不写云端）。
    MergePreview {
        request_id: u64,
        library_stamp: String,
        target: CloudSyncTarget,
        expected_library_id: Option<String>,
        dest_root: PathBuf,
        dest_name: String,
    },
    /// 非空库合并：本机导入原库内容到暂存合并库（仍不写云端）。
    MergeApply {
        request_id: u64,
        library_stamp: String,
        dest_root: PathBuf,
    },
    /// 取消正在进行的合并预览/准备。
    MergeCancel,
    /// 丢弃已生成但未采用的合并预览暂存图库。
    MergeDiscard { dest_root: PathBuf },
    /// 创建/加入/立即同步/重试隔离项。
    Run {
        request_id: u64,
        library_stamp: String,
        action: CloudSyncAction,
        target: CloudSyncTarget,
        expected_library_id: Option<String>,
    },
    /// 读取本地冲突原稿列表。
    Conflicts {
        request_id: u64,
        library_stamp: String,
    },
    /// 安全读取正文冲突副本（仅图库内 conflict-*content.md 文本）。
    ReadConflictBody {
        request_id: u64,
        library_stamp: String,
        path: PathBuf,
    },
    /// 采用某个冲突原稿标题。
    ResolveTitle {
        request_id: u64,
        library_stamp: String,
        item_id: ItemId,
        title: String,
    },
    /// 更新当前会话的自动同步配置（仅内存凭据）。
    UpdateSession {
        library_stamp: String,
        target: Option<CloudSyncTarget>,
        auto_sync: bool,
        trigger: bool,
    },
    /// 异步剪藏成功落盘后，按所属图库安排合并同步。
    LocalChange { library_stamp: String },
    /// 窗口回到前台：自动同步开启时检查一次。
    Foreground { library_stamp: String },
    /// 恢复非敏感限流等待截止时间（重启后仍不得在到期前发起网络请求）。
    RetryFloor {
        library_stamp: String,
        target: CloudSyncTarget,
        retry_after_until_ms: i64,
    },
    /// 断开连接：取消任务与自动同步，不动本地图库。
    Disconnect { library_stamp: String },
    /// 退出/关窗：停止后台同步线程且不再自动重启。
    Shutdown,
}
