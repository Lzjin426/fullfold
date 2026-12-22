//! 图库迁移与整库导出的后台任务载荷（独立文件，保持 `protocol.rs` 体量红线）。

use super::*;

/// 迁移 / 导出后台任务：请求号与库代次用于丢弃迟到回包，`cancel` 由界面持有用于取消。
pub struct MigrationJob {
    pub request_id: u64,
    pub library_gen: u64,
    pub cancel: Arc<AtomicBool>,
    pub op: MigrationJobOp,
}

/// 具体迁移 / 导出操作参数。
pub enum MigrationJobOp {
    ScanFolder {
        source: PathBuf,
    },
    ScanEagle {
        library_root: PathBuf,
    },
    ImportFolder {
        source: PathBuf,
        preserve_folders: bool,
        skip_duplicates: bool,
    },
    ImportEagle {
        library_root: PathBuf,
        skip_duplicates: bool,
        skip_deleted: bool,
    },
    ScanExport {
        dest: PathBuf,
        markdown: bool,
    },
    Export {
        dest: PathBuf,
        markdown: bool,
        redact_local_paths: bool,
        zip: bool,
    },
}
