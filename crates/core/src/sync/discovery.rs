//! 云端图库一层只读发现：只接受有效 Fullfold 库头，复用各存储的受限请求能力。

use std::time::Duration;

use super::protocol::validate_library_id;
use super::{RemoteLibrary, SYNC_PROTOCOL};
use crate::api::{CloudSyncErrorKind, CoreError, classify_cloud_sync_error};

/// 读取单个远端 `library.json` 的字节上限（库头本身很小，防超大对象占据内存）。
pub(crate) const MAX_LIBRARY_HEADER_BYTES: u64 = 16 * 1024;
/// 每次显式发现最多检查的直接子目录数（有界请求）。
pub(crate) const MAX_DIRECT_LIBRARY_CHILDREN: usize = 64;
/// S3 列表最多跟随的续页数（有界分页）。
pub(crate) const MAX_LIBRARY_LIST_PAGES: usize = 8;
/// 一次显式发现的总时长上限，超时保留已读结果并标记未列全。
pub(crate) const MAX_LIBRARY_DISCOVERY_DURATION: Duration = Duration::from_secs(12);

/// 单个候选位置库头的有界读取结果。
pub(crate) enum LibraryHeaderRead {
    /// 合法可用库头，含图库 ID。
    Valid(String),
    /// 不存在、超限或不是受支持的 Fullfold 库头，不作为候选。
    Absent,
    /// 读取在预算内未完成（例如重试前已消耗部分预算），不能据此断言不存在。
    Partial,
}

/// 校验并返回可用云端库头里的图库 ID；损坏、协议不支持或身份非法一律不可选。
pub(crate) fn valid_library_id(bytes: &[u8]) -> Option<String> {
    let header: RemoteLibrary = serde_json::from_slice(bytes).ok()?;
    if header.protocol != SYNC_PROTOCOL {
        return None;
    }
    validate_library_id(&header.library_id).ok()?;
    Some(header.library_id)
}

/// 子目录库头读取失败时区分「局部权限不可见（保留为部分结果）」与应中止的全局错误。
pub(crate) fn child_header_error_is_partial(error: &CoreError) -> bool {
    classify_cloud_sync_error(error) == CloudSyncErrorKind::PermissionDenied
}

/// 规范化候选目录/前缀段：拒绝空段、点段、分隔符与控制字符。
pub(crate) fn valid_scope_segment(raw: &str) -> Option<&str> {
    let segment = raw.strip_suffix('/').unwrap_or(raw);
    if segment.is_empty()
        || segment == "."
        || segment == ".."
        || segment.contains('/')
        || segment
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\\' | '?' | '#'))
    {
        return None;
    }
    Some(segment)
}
