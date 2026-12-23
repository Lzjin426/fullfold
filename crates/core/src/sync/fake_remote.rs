//! 内存假服务端 [`MemoryRemote`]：仅用于测试、演练与黑盒断言，不是生产后端。
//!
//! 它实现 [`SyncRemote`] 的全部条件写语义，并支持注入单次/多次故障、限流、
//! 配额上限、强制 `Conflict` 与「另一设备并发改 head」的钩子，同时记录每次上传
//! 的对象内容与调用计数，供测试验证同步引擎的上传清单与冲突恢复行为。

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use crate::sync::protocol::{
    verify_object_for_key, Head, ObjectKey, CHUNK_SIZE_BYTES, CHUNK_THRESHOLD_BYTES,
};
use crate::sync::remote::{HeadRef, RemoteError, RemoteErrorKind, SyncRemote};

#[derive(Default)]
struct State {
    objects: BTreeMap<String, Vec<u8>>,
    head: Option<HeadRef>,
    next_token: u64,
    fail_next: VecDeque<RemoteError>,
    rate_limit_remaining: usize,
    rate_limit_retry_after: Option<Duration>,
    force_conflict_remaining: usize,
    pending_concurrent_head: Option<Head>,
    quota_bytes: Option<u64>,
    put_object_calls: u64,
    put_head_calls: u64,
    get_object_calls: u64,
    delete_object_calls: u64,
    get_head_calls: u64,
    test_connection_calls: u64,
    put_object_log: Vec<(ObjectKey, Vec<u8>)>,
    head_put_log: Vec<(Option<HeadRef>, Head)>,
    last_put_object: Option<(ObjectKey, Vec<u8>)>,
    last_put_head: Option<HeadRef>,
}

impl State {
    fn fresh_token(&mut self) -> Option<String> {
        self.next_token += 1;
        Some(format!("mem-etag-{:08}", self.next_token))
    }

    fn total_object_bytes(&self) -> u64 {
        self.objects
            .values()
            .map(|bytes| bytes.len() as u64)
            .sum()
    }

    fn set_head_as_other_device(&mut self, head: Head) -> HeadRef {
        let token = self.fresh_token();
        let head_ref = HeadRef { head, token };
        self.head = Some(head_ref.clone());
        head_ref
    }
}

/// 线程安全的同步内存假服务端。
///
/// 所有对象与头部都放在一把互斥锁后，可跨线程共享（`Arc<MemoryRemote>`）。
/// 故障注入按「先入先出」消耗：`fail_next` 优先于 `rate_limit`，两者都会让
/// 下一次 `SyncRemote` 调用返回对应错误（不执行真实写入）。
#[derive(Default)]
pub struct MemoryRemote {
    state: Mutex<State>,
}

impl MemoryRemote {
    /// 创建空的假服务端（无对象、无 head）。
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn check_faults(state: &mut State) -> Result<(), RemoteError> {
        if let Some(error) = state.fail_next.pop_front() {
            return Err(error);
        }
        if state.rate_limit_remaining > 0 {
            state.rate_limit_remaining -= 1;
            return Err(RemoteError::new(RemoteErrorKind::RateLimited {
                retry_after: state.rate_limit_retry_after,
            }));
        }
        Ok(())
    }

    /// 让下一次任意远端调用返回给定错误（仅一次）。
    pub fn fail_next(&self, error: RemoteError) {
        self.lock().fail_next.push_back(error);
    }

    /// 让接下来 `count` 次远端调用依次返回同一个错误。
    pub fn fail_next_n(&self, count: usize, error: RemoteError) {
        let mut state = self.lock();
        for _ in 0..count {
            state.fail_next.push_back(error.clone());
        }
    }

    /// 让接下来 `count` 次远端调用返回限流错误（429/503 语义）。
    pub fn set_rate_limit(&self, count: usize, retry_after: Option<Duration>) {
        let mut state = self.lock();
        state.rate_limit_remaining = count;
        state.rate_limit_retry_after = retry_after;
    }

    /// 设置对象内容总字节配额上限；`None` 取消限制。
    pub fn set_quota_bytes(&self, limit: Option<u64>) {
        self.lock().quota_bytes = limit;
    }

    /// 读取当前对象配额上限。
    pub fn quota_bytes(&self) -> Option<u64> {
        self.lock().quota_bytes
    }

    /// 让接下来 `count` 次 `put_head` 直接返回 `Conflict`（不写入）。
    pub fn force_conflict_next(&self, count: usize) {
        self.lock().force_conflict_remaining = count;
    }

    /// 模拟另一设备在下一次 `put_head` 比较前抢先写入 `head`。
    ///
    /// 接下来如常调用 `put_head` 会因远端已变而返回带最新头部的 `Conflict`。
    pub fn inject_concurrent_head_before_next_put(&self, head: Head) {
        self.lock().pending_concurrent_head = Some(head);
    }

    /// 立即以「另一设备」身份替换远端头部并返回新的 [`HeadRef`]。
    pub fn replace_head_as_other_device(&self, head: Head) -> HeadRef {
        self.lock().set_head_as_other_device(head)
    }

    /// 清除全部故障注入、限流、强制冲突与待注入并发头。
    pub fn clear_faults(&self) {
        let mut state = self.lock();
        state.fail_next.clear();
        state.rate_limit_remaining = 0;
        state.rate_limit_retry_after = None;
        state.force_conflict_remaining = 0;
        state.pending_concurrent_head = None;
    }

    /// 当前远端头部快照。
    pub fn head(&self) -> Option<HeadRef> {
        self.lock().head.clone()
    }

    /// 已存对象相对路径列表（不含 head）。
    pub fn stored_keys(&self) -> Vec<String> {
        self.lock().objects.keys().cloned().collect()
    }

    /// 按相对路径读取已存对象内容（不消耗调用计数）。
    pub fn stored_object(&self, relative_path: &str) -> Option<Vec<u8>> {
        self.lock().objects.get(relative_path).cloned()
    }

    /// 按对象键读取已存对象内容（不消耗调用计数）。
    pub fn stored_key(&self, key: &ObjectKey) -> Option<Vec<u8>> {
        self.stored_object(&key.relative_path())
    }

    /// 当前全部已存对象（相对路径 → 内容快照）。
    pub fn stored_objects(&self) -> BTreeMap<String, Vec<u8>> {
        self.lock().objects.clone()
    }

    /// `put_object` 调用次数（含失败与冲突）。
    pub fn put_object_calls(&self) -> u64 {
        self.lock().put_object_calls
    }

    /// `put_head` 调用次数（含失败与冲突）。
    pub fn put_head_calls(&self) -> u64 {
        self.lock().put_head_calls
    }

    /// `get_head` 调用次数。
    pub fn get_head_calls(&self) -> u64 {
        self.lock().get_head_calls
    }

    /// `get_object` 调用次数。
    pub fn get_object_calls(&self) -> u64 {
        self.lock().get_object_calls
    }

    /// `delete_object` 调用次数。
    pub fn delete_object_calls(&self) -> u64 {
        self.lock().delete_object_calls
    }

    /// `test_connection` 调用次数。
    pub fn test_connection_calls(&self) -> u64 {
        self.lock().test_connection_calls
    }

    /// 最近一次成功写入的对象键与内容。
    pub fn last_put_object(&self) -> Option<(ObjectKey, Vec<u8>)> {
        self.lock().last_put_object.clone()
    }

    /// 全部成功写入的对象键与内容（按写入顺序）。
    pub fn put_object_log(&self) -> Vec<(ObjectKey, Vec<u8>)> {
        self.lock().put_object_log.clone()
    }

    /// 实际成功上传的对象内容快照（同键以最后一次为准，按相对路径索引）。
    pub fn uploaded_objects(&self) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        for (key, bytes) in &self.lock().put_object_log {
            out.insert(key.relative_path(), bytes.clone());
        }
        out
    }

    /// 最近一次成功写入的 head 输入 `(expected, new)`。
    pub fn last_put_head_input(&self) -> Option<(Option<HeadRef>, Head)> {
        self.lock().head_put_log.last().cloned()
    }

    /// 最近一次成功写入后返回的头部引用。
    pub fn last_put_head_result(&self) -> Option<HeadRef> {
        self.lock().last_put_head.clone()
    }

    /// 全部成功写入的 head 输入日志（按写入顺序）。
    pub fn head_put_log(&self) -> Vec<(Option<HeadRef>, Head)> {
        self.lock().head_put_log.clone()
    }

    /// 当前已存对象的总字节数。
    pub fn used_bytes(&self) -> u64 {
        self.lock().total_object_bytes()
    }
}

impl SyncRemote for MemoryRemote {
    fn test_connection(&self) -> Result<(), RemoteError> {
        let mut state = self.lock();
        state.test_connection_calls += 1;
        Self::check_faults(&mut state)
    }

    fn get_head(&self) -> Result<Option<HeadRef>, RemoteError> {
        let mut state = self.lock();
        state.get_head_calls += 1;
        Self::check_faults(&mut state)?;
        Ok(state.head.clone())
    }

    fn put_head(&self, expected: Option<&HeadRef>, new: &Head) -> Result<HeadRef, RemoteError> {
        let mut state = self.lock();
        state.put_head_calls += 1;
        new.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        Self::check_faults(&mut state)?;
        if state.force_conflict_remaining > 0 {
            state.force_conflict_remaining -= 1;
            return Err(RemoteError::new(RemoteErrorKind::Conflict {
                current: state.head.clone(),
            }));
        }
        if let Some(concurrent) = state.pending_concurrent_head.take() {
            state.set_head_as_other_device(concurrent);
        }
        if state.head.as_ref() != expected {
            return Err(RemoteError::new(RemoteErrorKind::Conflict {
                current: state.head.clone(),
            }));
        }
        let token = state.fresh_token();
        let result = HeadRef {
            head: new.clone(),
            token,
        };
        state.head = Some(result.clone());
        state
            .head_put_log
            .push((expected.cloned(), new.clone()));
        state.last_put_head = Some(result.clone());
        Ok(result)
    }

    fn object_exists(&self, key: &ObjectKey) -> Result<bool, RemoteError> {
        let mut state = self.lock();
        Self::check_faults(&mut state)?;
        Ok(state.objects.contains_key(&key.relative_path()))
    }

    fn get_object(&self, key: &ObjectKey) -> Result<Option<Vec<u8>>, RemoteError> {
        let mut state = self.lock();
        state.get_object_calls += 1;
        Self::check_faults(&mut state)?;
        key.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let Some(bytes) = state.objects.get(&key.relative_path()).cloned() else {
            return Ok(None);
        };
        verify_object_for_key(key, &bytes)
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        Ok(Some(bytes))
    }

    fn put_object(&self, key: &ObjectKey, bytes: &[u8]) -> Result<(), RemoteError> {
        let mut state = self.lock();
        state.put_object_calls += 1;
        Self::check_faults(&mut state)?;
        key.validate()
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let size = bytes.len() as u64;
        match key {
            ObjectKey::Blob(_) if size > CHUNK_THRESHOLD_BYTES => {
                return Err(RemoteError::protocol(format!(
                    "Blob 超过 {CHUNK_THRESHOLD_BYTES} 字节上限，应改用分块"
                )));
            }
            ObjectKey::Chunk(_) if size == 0 || size > CHUNK_SIZE_BYTES => {
                return Err(RemoteError::protocol(format!(
                    "Chunk 大小非法：{size} 字节"
                )));
            }
            _ => {}
        }
        verify_object_for_key(key, bytes)
            .map_err(|error| RemoteError::protocol(error.to_string()))?;
        let relative = key.relative_path();
        if let Some(limit) = state.quota_bytes {
            let existing = state
                .objects
                .get(&relative)
                .map(|old| old.len() as u64)
                .unwrap_or(0);
            let used_without = state.total_object_bytes().saturating_sub(existing);
            let next_used = used_without.saturating_add(bytes.len() as u64);
            if next_used > limit {
                return Err(RemoteError::new(RemoteErrorKind::QuotaExceeded));
            }
        }
        state.objects.insert(relative, bytes.to_vec());
        state.put_object_log.push((key.clone(), bytes.to_vec()));
        state.last_put_object = Some((key.clone(), bytes.to_vec()));
        Ok(())
    }

    fn delete_object(&self, key: &ObjectKey) -> Result<(), RemoteError> {
        let mut state = self.lock();
        state.delete_object_calls += 1;
        Self::check_faults(&mut state)?;
        state.objects.remove(&key.relative_path());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::protocol::sha256_hex;

    fn head(seq: u64, seed: &[u8]) -> Head {
        Head::new(
            seq,
            sha256_hex(seed),
            format!("head-{seq}"),
            1_700_000_000_000 + seq as i64,
            "alice-device",
        )
    }

    #[test]
    fn conditional_head_write_and_conflict() {
        let remote = MemoryRemote::new();
        let first = remote.put_head(None, &head(1, b"a")).unwrap();
        assert!(first.token.is_some());
        let err = remote.put_head(None, &head(2, b"b")).unwrap_err();
        assert!(matches!(err.kind, RemoteErrorKind::Conflict { current: Some(_) }));
        let second = remote.put_head(Some(&first), &head(2, b"b")).unwrap();
        assert_eq!(remote.head().unwrap().head.seq, 2);

        remote.inject_concurrent_head_before_next_put(head(9, b"z"));
        let err = remote.put_head(Some(&second), &head(3, b"c")).unwrap_err();
        match err.kind {
            RemoteErrorKind::Conflict { current: Some(current) } => assert_eq!(current.head.seq, 9),
            other => panic!("unexpected: {other:?}"),
        }
        assert_eq!(remote.put_head_calls(), 4);
        assert_eq!(remote.head_put_log().len(), 2);
    }

    #[test]
    fn quota_and_injected_errors() {
        let remote = MemoryRemote::new();
        let key = ObjectKey::Blob(sha256_hex(b"12345"));
        remote.set_quota_bytes(Some(4));
        assert_eq!(
            remote.put_object(&key, b"12345").unwrap_err().kind,
            RemoteErrorKind::QuotaExceeded
        );
        remote.set_quota_bytes(None);
        remote.set_rate_limit(1, Some(Duration::from_secs(3)));
        let err = remote.get_head().unwrap_err();
        assert_eq!(err.retry_after(), Some(Duration::from_secs(3)));
        remote.fail_next(RemoteError::new(RemoteErrorKind::Network));
        assert_eq!(remote.get_head().unwrap_err().kind, RemoteErrorKind::Network);
        assert_eq!(remote.get_head().unwrap(), None);
        assert_eq!(remote.put_object_calls(), 1);
    }

    #[test]
    fn object_integrity_matches_remote_contract() {
        let remote = MemoryRemote::new();
        let good = b"good content";
        let good_key = ObjectKey::Blob(sha256_hex(good));
        remote.put_object(&good_key, good).unwrap();
        assert_eq!(remote.get_object(&good_key).unwrap(), Some(good.to_vec()));
        let logged = remote.put_object_log().len();

        // 错键（格式非法）与内容哈希不匹配
        let bad_format = ObjectKey::Blob("not-a-sha".to_string());
        assert!(matches!(
            remote.put_object(&bad_format, good).unwrap_err().kind,
            RemoteErrorKind::Protocol(_)
        ));
        assert!(matches!(
            remote.get_object(&bad_format).unwrap_err().kind,
            RemoteErrorKind::Protocol(_)
        ));
        let other_key = ObjectKey::Blob(sha256_hex(b"expected"));
        assert!(matches!(
            remote.put_object(&other_key, good).unwrap_err().kind,
            RemoteErrorKind::Protocol(_)
        ));
        assert_eq!(remote.put_object_log().len(), logged);

        // 超限：Blob > 32 MiB、Chunk 为 0 或 > 8 MiB
        let huge_blob = ObjectKey::Blob(sha256_hex(b"unused"));
        let big = vec![0u8; CHUNK_THRESHOLD_BYTES as usize + 1];
        assert!(matches!(
            remote.put_object(&huge_blob, &big).unwrap_err().kind,
            RemoteErrorKind::Protocol(_)
        ));
        let empty_chunk = ObjectKey::Chunk(sha256_hex(b""));
        assert!(matches!(
            remote.put_object(&empty_chunk, b"").unwrap_err().kind,
            RemoteErrorKind::Protocol(_)
        ));
        let big_chunk_bytes = vec![0u8; CHUNK_SIZE_BYTES as usize + 1];
        let big_chunk = ObjectKey::Chunk(sha256_hex(&big_chunk_bytes));
        assert!(matches!(
            remote.put_object(&big_chunk, &big_chunk_bytes).unwrap_err().kind,
            RemoteErrorKind::Protocol(_)
        ));

        // 被篡改对象读取 → Protocol
        remote
            .state
            .lock()
            .unwrap()
            .objects
            .insert(good_key.relative_path(), b"tampered".to_vec());
        assert!(matches!(
            remote.get_object(&good_key).unwrap_err().kind,
            RemoteErrorKind::Protocol(_)
        ));
    }
}
