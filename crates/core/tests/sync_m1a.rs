//! M1a 同步协议、内存假服务端与 S3 SigV4 后端的集成回归。
//!
//! S3 用例只连接本机 `127.0.0.1` 临时 TCP stub，不访问外网、不读写真实图库。

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use fullfold_core::net::direct_agent_with_timeouts;
use fullfold_core::sync::{
    chunk_plan, read_chunk_bytes, scan_file, sha256_hex, verify_object, ChunkSpec, Commit,
    FileIndex, Head, MemoryRemote, ObjectKey, ProtocolError, RemoteError, RemoteErrorKind,
    S3Config, S3Remote, SyncRemote, Tree, TreeEntry, CHUNK_SIZE_BYTES, CHUNK_THRESHOLD_BYTES,
    HEAD_FILE_NAME,
};
use sha2::{Digest, Sha256};

fn sha_of(byte: u8) -> String {
    format!("{byte:02x}").repeat(32)
}

fn sample_head(seq: u64) -> Head {
    Head::new(
        seq,
        sha256_hex(format!("commit-{seq}").as_bytes()),
        format!("head-{seq}"),
        1_700_000_000_000 + seq as i64,
        "alice-device",
    )
}

fn direct_agent() -> ureq::Agent {
    direct_agent_with_timeouts(Duration::from_secs(3), Duration::from_secs(5), 0)
}

fn remote_for(_stub: &Stub, config: S3Config) -> S3Remote {
    S3Remote::with_agent(config, direct_agent()).expect("构造 S3Remote")
}

// ---------------------------------------------------------------- 协议对象

#[test]
fn sync_protocol_objects_are_content_addressed() {
    let blob = b"hello fullfold";
    let blob_sha = sha256_hex(blob);
    assert!(verify_object(blob, &blob_sha).is_ok());
    assert!(matches!(
        verify_object(b"tampered", &blob_sha),
        Err(ProtocolError::HashMismatch { .. })
    ));
    let key = ObjectKey::Blob(blob_sha.clone());
    assert_eq!(key.relative_path(), format!("o/{blob_sha}"));
    assert_eq!(
        ObjectKey::parse_relative(&key.relative_path()).unwrap(),
        key
    );

    let tree = Tree::new(vec![
        TreeEntry {
            path: "z/photo.jpg".into(),
            sha: sha_of(0x11),
            size: 120,
            chunked: false,
        },
        TreeEntry {
            path: "文件夹/article.md".into(),
            sha: sha_of(0x22),
            size: 42,
            chunked: false,
        },
    ])
    .unwrap();
    assert_eq!(tree.entries[0].path, "z/photo.jpg");
    assert_eq!(tree.entries[1].path, "文件夹/article.md");
    let tree_bytes = tree.canonical_bytes();
    assert_eq!(Tree::parse(&tree_bytes).unwrap(), tree);
    assert_eq!(tree.sha(), sha256_hex(&tree_bytes));

    let commit = Commit::new(
        7,
        tree.sha(),
        vec![sha_of(0x33)],
        "alice-device",
        "Alice 的电脑",
        1_700_000_000_123,
        "同步测试",
    );
    let commit_bytes = commit.canonical_bytes();
    assert_eq!(Commit::parse(&commit_bytes).unwrap(), commit);
    assert_eq!(commit.sha(), sha256_hex(&commit_bytes));
    let mut bad_format = commit.clone();
    bad_format.format = 9;
    assert!(matches!(
        Commit::parse(&bad_format.canonical_bytes()),
        Err(ProtocolError::UnsupportedVersion { field: "format", .. })
    ));
    let mut bad_enc = commit;
    bad_enc.enc = "zstd".into();
    assert!(Commit::parse(&bad_enc.canonical_bytes()).is_err());

    let head = sample_head(1);
    let head_bytes = head.to_json_bytes();
    assert_eq!(Head::parse(&head_bytes).unwrap(), head);
    let mut bad_head = head;
    bad_head.v = 2;
    assert!(matches!(
        Head::parse(&bad_head.to_json_bytes()),
        Err(ProtocolError::UnsupportedVersion { field: "v", .. })
    ));

    let chunks = vec![
        ChunkSpec {
            sha: sha_of(0x44),
            size: CHUNK_SIZE_BYTES,
        },
        ChunkSpec {
            sha: sha_of(0x55),
            size: 7,
        },
    ];
    let index = FileIndex::new(sha_of(0x66), CHUNK_SIZE_BYTES + 7, chunks).unwrap();
    let index_bytes = index.canonical_bytes();
    assert_eq!(FileIndex::parse(&index_bytes).unwrap(), index);
    assert_eq!(index.sha(), sha256_hex(&index_bytes));
    assert!(FileIndex::new(sha_of(0x66), 1, vec![]).is_err());
}

#[test]
fn sync_large_file_streaming_plan_and_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.bin");
    let size = CHUNK_THRESHOLD_BYTES + 3;
    let mut bytes = vec![0u8; size as usize];
    for (i, slot) in bytes.iter_mut().enumerate() {
        *slot = (i % 251) as u8;
    }
    std::fs::write(&path, &bytes).unwrap();
    let plan = chunk_plan(size).unwrap();
    assert!(plan.chunked);
    assert_eq!(plan.chunk_count(), 5);
    assert_eq!(plan.chunk_sizes, vec![
        CHUNK_SIZE_BYTES,
        CHUNK_SIZE_BYTES,
        CHUNK_SIZE_BYTES,
        CHUNK_SIZE_BYTES,
        3
    ]);

    let scanned = scan_file(&path).unwrap();
    assert_eq!(scanned.size, size);
    assert_eq!(scanned.sha256, sha256_hex(&bytes));
    assert_eq!(scanned.chunks.len(), 5);
    let mut whole = Sha256::new();
    for (idx, spec) in scanned.chunks.iter().enumerate() {
        let chunk = read_chunk_bytes(&path, &scanned.plan, idx).unwrap();
        assert_eq!(chunk.len() as u64, spec.size);
        assert_eq!(sha256_hex(&chunk), spec.sha);
        whole.update(&chunk);
    }
    assert_eq!(format!("{:x}", whole.finalize()), scanned.sha256);
    assert!(read_chunk_bytes(&path, &scanned.plan, 5).is_err());
}

// ---------------------------------------------------------------- 内存假服务端

#[test]
fn sync_memory_remote_full_flow_faults() {
    let remote = MemoryRemote::new();
    remote.test_connection().unwrap();

    let blob = b"item content";
    let blob_key = ObjectKey::Blob(sha256_hex(blob));
    remote.put_object(&blob_key, blob).unwrap();
    assert_eq!(remote.put_object_calls(), 1);
    assert_eq!(remote.last_put_object().unwrap().0, blob_key);
    assert_eq!(remote.uploaded_objects().get(&blob_key.relative_path()).unwrap(), blob);
    assert!(remote.object_exists(&blob_key).unwrap());
    assert_eq!(remote.get_object(&blob_key).unwrap().as_deref(), Some(blob.as_slice()));
    remote.delete_object(&blob_key).unwrap();
    assert!(!remote.object_exists(&blob_key).unwrap());
    assert_eq!(remote.get_object(&blob_key).unwrap(), None);

    let head1 = sample_head(1);
    let ref1 = remote.put_head(None, &head1).unwrap();
    assert!(ref1.token.is_some());
    assert_eq!(remote.head().unwrap(), ref1);
    assert_eq!(
        remote.put_head(None, &sample_head(2)).unwrap_err().kind,
        RemoteErrorKind::Conflict {
            current: Some(ref1.clone())
        }
    );
    let ref2 = remote.put_head(Some(&ref1), &sample_head(2)).unwrap();
    assert_eq!(ref2.head.seq, 2);
    assert_eq!(remote.last_put_head_input().unwrap().1.seq, 2);
    assert_eq!(remote.head_put_log().len(), 2);

    // 另一设备并发改 head：下一次 put_head 必冲突且带回最新头部
    let other = sample_head(9);
    let injected = remote.replace_head_as_other_device(other.clone());
    assert_eq!(injected.head, other);
    let err = remote.put_head(Some(&ref2), &sample_head(3)).unwrap_err();
    match err.kind {
        RemoteErrorKind::Conflict { current: Some(current) } => assert_eq!(current.head, other),
        other => panic!("expected conflict, got {other:?}"),
    }
    let current = remote.get_head().unwrap().unwrap();
    remote.inject_concurrent_head_before_next_put(sample_head(10));
    let err = remote.put_head(Some(&current), &sample_head(11)).unwrap_err();
    assert!(matches!(err.kind, RemoteErrorKind::Conflict { current: Some(ref c) } if c.head.seq == 10));

    // 强制冲突 / 故障 / 限流 / 配额
    let current = remote.get_head().unwrap().unwrap();
    remote.force_conflict_next(1);
    assert!(matches!(
        remote.put_head(Some(&current), &sample_head(12)).unwrap_err().kind,
        RemoteErrorKind::Conflict { .. }
    ));
    remote.fail_next(RemoteError::new(RemoteErrorKind::Server { status: 500 }));
    assert!(remote.put_head(Some(&current), &sample_head(12)).unwrap_err().is_retryable());

    let big_key = ObjectKey::Blob(sha256_hex(b"123456"));
    remote.set_quota_bytes(Some(4));
    assert_eq!(
        remote.put_object(&big_key, b"123456").unwrap_err().kind,
        RemoteErrorKind::QuotaExceeded
    );
    remote.set_quota_bytes(None);

    remote.set_rate_limit(1, Some(Duration::from_secs(2)));
    let limited = remote.get_head().unwrap_err();
    assert_eq!(limited.retry_after(), Some(Duration::from_secs(2)));
    assert!(limited.is_retryable());
    remote.clear_faults();
    assert!(remote.get_head().is_ok());

    // 并发共享安全：多线程写入不同对象
    let shared = Arc::new(MemoryRemote::new());
    let handles: Vec<_> = (0..4u8)
        .map(|i| {
            let remote = shared.clone();
            thread::spawn(move || {
                let payload = vec![i; 64];
                let key = ObjectKey::Blob(sha256_hex(&payload));
                remote.put_object(&key, &payload).unwrap();
                assert_eq!(remote.get_object(&key).unwrap().unwrap(), payload);
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(shared.put_object_calls(), 4);
    assert_eq!(shared.stored_keys().len(), 4);
}

// ---------------------------------------------------------------- S3 stub

#[derive(Clone, Default)]
struct StubConfig {
    reject_conditional: bool,
    /// 模拟 R2 等对象存储：GET 返回弱 ETag（`W/"<md5>"`），PUT 响应仍为强 ETag。
    weak_get_etag: bool,
    list_error: Option<(u16, String)>,
    put_object_error: Option<(u16, String)>,
}

#[derive(Clone)]
struct Override {
    method: String,
    path_contains: String,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

#[derive(Clone)]
struct RecordedRequest {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

struct StubState {
    config: StubConfig,
    objects: BTreeMap<String, Vec<u8>>,
    etags: BTreeMap<String, String>,
    etag_seq: u64,
    requests: Vec<RecordedRequest>,
    overrides: VecDeque<Override>,
}

struct Stub {
    addr: String,
    state: Arc<Mutex<StubState>>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Stub {
    fn start(config: StubConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let state = Arc::new(Mutex::new(StubState {
            config,
            objects: BTreeMap::new(),
            etags: BTreeMap::new(),
            etag_seq: 0,
            requests: Vec::new(),
            overrides: VecDeque::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let join = {
            let state = state.clone();
            let stop = stop.clone();
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            // 每连接独立线程：单个慢/半开连接不能卡住后续请求，
                            // 并发请求下也不会互相串行阻塞。
                            let state = state.clone();
                            thread::spawn(move || handle_connection(stream, &state));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(error) if is_transient_accept_error(&error) => {
                            // Windows 并发负载下可能返回连接被重置/中止等瞬时错误，
                            // 短退避继续监听而不是让 stub 线程静默退出。
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => thread::sleep(Duration::from_millis(10)),
                    }
                }
            })
        };
        Self {
            addr,
            state,
            stop,
            join: Some(join),
        }
    }

    fn config(&self, prefix: &str) -> S3Config {
        S3Config::new(
            format!("http://{}", self.addr),
            "my-bucket",
            "alice-access",
            "alice-secret",
        )
        .with_prefix(prefix)
    }

    fn push_override(
        &self,
        method: &str,
        path_contains: &str,
        status: u16,
        headers: Vec<(&str, &str)>,
        body: Vec<u8>,
    ) {
        self.state.lock().unwrap().overrides.push_back(Override {
            method: method.to_string(),
            path_contains: path_contains.to_string(),
            status,
            headers: headers
                .into_iter()
                .map(|(n, v)| (n.to_string(), v.to_string()))
                .collect(),
            body,
        });
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.state.lock().unwrap().requests.clone()
    }

    fn object(&self, path: &str) -> Option<Vec<u8>> {
        self.state.lock().unwrap().objects.get(path).cloned()
    }

    fn put_raw(&self, path: &str, body: &[u8]) {
        let mut state = self.state.lock().unwrap();
        state.etag_seq += 1;
        let etag = format!("\"etag-{}\"", state.etag_seq);
        state.etags.insert(path.to_string(), etag);
        state.objects.insert(path.to_string(), body.to_vec());
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn xml_error(code: &str) -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Error><Code>{code}</Code></Error>"
    )
    .into_bytes()
}

fn is_transient_accept_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::Interrupted
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::WouldBlock
    )
}

/// 读取一段数据；兼容阻塞流上偶发的非致命错误（`Interrupted`/`WouldBlock`）。
/// 返回 `Ok(0)` 表示对端关闭，返回 `Err(())` 表示阻塞超时或连接失败。
fn read_chunk(stream: &mut TcpStream, temp: &mut [u8]) -> Result<usize, ()> {
    let started = Instant::now();
    loop {
        match stream.read(temp) {
            Ok(read) => return Ok(read),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                // Windows 上 accept 出的套接字可能继承监听套接字的非阻塞属性；
                // handle_connection 里已切回阻塞，这里再兜底等待可读，并用本地
                // 截止时间兜住 `SO_RCVTIMEO` 返回的 WouldBlock。
                if started.elapsed() >= Duration::from_secs(5) {
                    return Err(());
                }
                thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return Err(()),
        }
    }
}

fn write_all_best_effort(stream: &mut TcpStream, data: &[u8]) {
    let started = Instant::now();
    let mut written = 0;
    while written < data.len() {
        match stream.write(&data[written..]) {
            Ok(0) => return,
            Ok(count) => written += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() >= Duration::from_secs(5) {
                    return;
                }
                thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return,
        }
    }
}

fn handle_connection(mut stream: TcpStream, state: &Arc<Mutex<StubState>>) {
    // Windows 的 accept 会继承监听套接字的非阻塞模式，这里显式恢复阻塞读，
    // 否则请求字节尚未到齐时首读会直接 WouldBlock 并提前关闭连接。
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut buffer = Vec::new();
    let mut temp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_subslice(&buffer, b"\r\n\r\n") {
            break pos;
        }
        match read_chunk(&mut stream, &mut temp) {
            Ok(0) | Err(()) => return,
            Ok(read) => buffer.extend_from_slice(&temp[..read]),
        }
    };
    let header_text = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let mut lines = header_text.split("\r\n");
    let Some(request_line) = lines.next() else {
        return;
    };
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let content_length: usize = headers
        .get("content-length")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let mut body = buffer[header_end + 4..].to_vec();
    while body.len() < content_length {
        match read_chunk(&mut stream, &mut temp) {
            Ok(0) | Err(()) => break,
            Ok(read) => body.extend_from_slice(&temp[..read]),
        }
    }
    body.truncate(content_length);
    let (status, extra_headers, response_body) = {
        let mut guard = state.lock().unwrap();
        guard.requests.push(RecordedRequest {
            method: method.clone(),
            target: target.clone(),
            headers: headers.clone(),
            body: body.clone(),
        });
        build_response(&mut guard, &method, &target, &headers, &body)
    };
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        412 => "Precondition Failed",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        507 => "Insufficient Storage",
        _ => "Status",
    };
    let mut out = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
        response_body.len()
    );
    for (name, value) in extra_headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    write_all_best_effort(&mut stream, out.as_bytes());
    write_all_best_effort(&mut stream, &response_body);
    let _ = stream.flush();
}

fn build_response(
    state: &mut StubState,
    method: &str,
    target: &str,
    headers: &BTreeMap<String, String>,
    body: &[u8],
) -> (u16, Vec<(String, String)>, Vec<u8>) {
    if let Some(pos) = state
        .overrides
        .iter()
        .position(|item| item.method == method && target.contains(&item.path_contains))
    {
        let item = state.overrides.remove(pos).unwrap();
        return (item.status, item.headers, item.body);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if query.contains("list-type=2") {
        if let Some((status, code)) = state.config.list_error.clone() {
            return (status, vec![], xml_error(&code));
        }
        return (200, vec![], b"<ListBucketResult/>".to_vec());
    }
    let has_if_match = headers.contains_key("if-match");
    let has_if_none_match = headers.contains_key("if-none-match");
    if method == "PUT" && state.config.reject_conditional && (has_if_match || has_if_none_match)
    {
        return (501, vec![], xml_error("NotImplemented"));
    }
    match method {
        "GET" => match state.objects.get(path) {
            Some(bytes) => {
                let etag = state.etags.get(path).cloned().unwrap_or_default();
                let etag = if state.config.weak_get_etag {
                    format!("W/{etag}")
                } else {
                    etag
                };
                (200, vec![("ETag".to_string(), etag)], bytes.clone())
            }
            None => (404, vec![], xml_error("NoSuchKey")),
        },
        "HEAD" => match state.objects.get(path) {
            Some(_) => {
                let etag = state.etags.get(path).cloned().unwrap_or_default();
                (200, vec![("ETag".to_string(), etag)], vec![])
            }
            None => (404, vec![], vec![]),
        },
        "PUT" => {
            if !path.ends_with("/head.json") {
                if let Some((status, code)) = state.config.put_object_error.clone() {
                    return (status, vec![], xml_error(&code));
                }
            } else {
                if has_if_none_match
                    && headers.get("if-none-match").map(String::as_str) == Some("*")
                    && state.objects.contains_key(path)
                {
                    return (412, vec![], xml_error("PreconditionFailed"));
                }
                if let Some(expected) = headers.get("if-match") {
                    if state.etags.get(path) != Some(expected) {
                        return (412, vec![], xml_error("PreconditionFailed"));
                    }
                }
            }
            state.etag_seq += 1;
            let etag = format!("\"etag-{}\"", state.etag_seq);
            state.etags.insert(path.to_string(), etag.clone());
            state.objects.insert(path.to_string(), body.to_vec());
            (200, vec![("ETag".to_string(), etag)], vec![])
        }
        "DELETE" => {
            if state.objects.remove(path).is_some() {
                state.etags.remove(path);
                (204, vec![], vec![])
            } else {
                (404, vec![], xml_error("NoSuchKey"))
            }
        }
        _ => (400, vec![], xml_error("InvalidRequest")),
    }
}

fn assert_signed_requests(requests: &[RecordedRequest]) {
    assert!(!requests.is_empty());
    for request in requests {
        assert!(request
            .headers
            .get("authorization")
            .is_some_and(|value| value.starts_with("AWS4-HMAC-SHA256 Credential=alice-access/")));
        let auth = request.headers.get("authorization").unwrap();
        assert!(auth.contains("/auto/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature="));
        assert_eq!(
            request.headers.get("x-amz-content-sha256").unwrap(),
            &sha256_hex(&request.body)
        );
        let amz_date = request.headers.get("x-amz-date").unwrap();
        assert_eq!(amz_date.len(), 16);
        assert!(amz_date.ends_with('Z'));
        for value in request.headers.values() {
            assert!(!value.contains("alice-secret"));
        }
    }
}

#[test]
fn sync_s3_remote_roundtrip_and_unicode_prefix() {
    let stub = Stub::start(StubConfig::default());
    let remote = remote_for(&stub, stub.config("中文 目录"));

    remote.test_connection().unwrap();
    let after_probe = stub.requests();
    assert!(after_probe
        .iter()
        .any(|r| r.method == "GET" && r.target.ends_with("list-type=2&max-keys=0")));
    let put_probe = after_probe
        .iter()
        .find(|r| r.method == "PUT" && r.target.contains(".fullfold-probe-"))
        .expect("写探测 PUT");
    assert!(put_probe
        .target
        .starts_with("/my-bucket/%E4%B8%AD%E6%96%87%20%E7%9B%AE%E5%BD%95/"));
    assert_eq!(
        put_probe.headers.get("content-type").map(String::as_str),
        Some("application/octet-stream")
    );
    assert!(after_probe
        .iter()
        .any(|r| r.method == "DELETE" && r.target == put_probe.target));
    assert!(stub
        .state
        .lock()
        .unwrap()
        .objects
        .keys()
        .all(|key| !key.contains(".fullfold-probe-")));

    assert!(remote.get_head().unwrap().is_none());

    let payload = b"blob bytes";
    let sha = sha256_hex(payload);
    let key = ObjectKey::Blob(sha.clone());
    remote.put_object(&key, payload).unwrap();
    let expected_path = format!(
        "/my-bucket/%E4%B8%AD%E6%96%87%20%E7%9B%AE%E5%BD%95/o/{sha}"
    );
    assert_eq!(stub.object(&expected_path).as_deref(), Some(payload.as_slice()));
    assert!(remote.object_exists(&key).unwrap());
    assert_eq!(remote.get_object(&key).unwrap().as_deref(), Some(payload.as_slice()));
    remote.delete_object(&key).unwrap();
    assert!(!remote.object_exists(&key).unwrap());
    assert_eq!(remote.get_object(&key).unwrap(), None);
    remote.delete_object(&key).unwrap();
    remote.put_object(&key, payload).unwrap();
    let signed_prefix = stub.config("中文 目录");
    assert_eq!(signed_prefix.prefix, "中文 目录");

    // 键哈希与内容不一致必须在发请求前拦截
    let wrong_key = ObjectKey::Blob(sha_of(0x99));
    let before = stub.requests().len();
    assert!(matches!(
        remote.put_object(&wrong_key, payload).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
    assert_eq!(stub.requests().len(), before);

    // 条件写 head：创建、冲突、成功、过期 token 冲突
    let head1 = sample_head(1);
    let ref1 = remote.put_head(None, &head1).unwrap();
    assert!(ref1.token.is_some());
    let fetched1 = remote.get_head().unwrap().unwrap();
    assert_eq!(fetched1.head, head1);
    assert_eq!(fetched1.token, ref1.token);
    let conflict = remote.put_head(None, &sample_head(2)).unwrap_err();
    match conflict.kind {
        RemoteErrorKind::Conflict { current: Some(current) } => assert_eq!(current.head, head1),
        other => panic!("expected conflict with current head, got {other:?}"),
    }
    let head2 = sample_head(2);
    let ref2 = remote.put_head(Some(&fetched1), &head2).unwrap();
    assert_ne!(ref2.token, ref1.token);
    assert_eq!(remote.get_head().unwrap().unwrap().head, head2);
    let stale = remote.put_head(Some(&fetched1), &sample_head(3)).unwrap_err();
    assert!(matches!(
        stale.kind,
        RemoteErrorKind::Conflict { current: Some(ref current) } if current.head == head2
    ));
    assert_eq!(
        stub.object(&format!("/my-bucket/中文 目录/head.json")),
        None,
        "原始对象路径只应出现在 HTTP 请求行里"
    );
    assert!(stub
        .object(&format!("/my-bucket/{}/head.json", encode_for_test("中文 目录")))
        .is_some());

    assert_signed_requests(&stub.requests());
}

fn encode_for_test(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

#[test]
fn sync_s3_put_head_fallback_when_conditional_rejected() {
    let stub = Stub::start(StubConfig {
        reject_conditional: true,
        ..StubConfig::default()
    });
    let remote = remote_for(&stub, stub.config("fullfold"));

    let head1 = sample_head(1);
    let ref1 = remote.put_head(None, &head1).unwrap();
    assert_eq!(ref1.head, head1);
    assert!(ref1.token.is_some());
    let requests = stub.requests();
    assert!(requests
        .iter()
        .any(|r| r.method == "PUT" && r.headers.contains_key("if-none-match")));
    assert!(requests
        .iter()
        .any(|r| r.method == "PUT" && !r.headers.contains_key("if-none-match")));
    assert!(requests.iter().any(|r| r.method == "GET"
        && r.target.ends_with(&format!("/{HEAD_FILE_NAME}"))));
    assert_eq!(remote.get_head().unwrap().unwrap().head, head1);

    // expected=None 但远端已有 head：回退路径先回读即冲突，不再无条件覆盖
    let unconditional_puts = |stub: &Stub| {
        stub.requests()
            .iter()
            .filter(|r| {
                r.method == "PUT"
                    && !r.headers.contains_key("if-none-match")
                    && !r.headers.contains_key("if-match")
            })
            .count()
    };
    assert_eq!(unconditional_puts(&stub), 1);
    let err = remote.put_head(None, &sample_head(99)).unwrap_err();
    assert!(matches!(
        err.kind,
        RemoteErrorKind::Conflict { current: Some(ref current) } if current.head == head1
    ));
    assert_eq!(unconditional_puts(&stub), 1);

    // 条件头被拒后：先回读校验 expected（命中 head1），无条件写入，再回读发现被
    // 改成 other → Conflict 且带回当前 head 与最新 ETag
    let other = sample_head(77);
    let token = ref1.token.clone().unwrap();
    stub.push_override(
        "GET",
        "/head.json",
        200,
        vec![("ETag", token.as_str())],
        head1.to_json_bytes(),
    );
    stub.push_override(
        "GET",
        "/head.json",
        200,
        vec![("ETag", "\"etag-other\"")],
        other.to_json_bytes(),
    );
    let err = remote.put_head(Some(&ref1), &sample_head(2)).unwrap_err();
    match err.kind {
        RemoteErrorKind::Conflict { current: Some(current) } => {
            assert_eq!(current.head, other);
            assert_eq!(current.token.as_deref(), Some("\"etag-other\""));
        }
        kind => panic!("expected conflict, got {kind:?}"),
    }
    assert_eq!(unconditional_puts(&stub), 2);
    assert_signed_requests(&stub.requests());
}

#[test]
fn sync_s3_weak_get_etag_is_normalized_for_if_match() {
    // 复现 R2：GET head.json 返回弱 ETag `W/"etag-N"`，若原样放进 If-Match
    // 会被 stub 判为不匹配返回 412；归一化后第二次提交应成功。
    let stub = Stub::start(StubConfig {
        weak_get_etag: true,
        ..StubConfig::default()
    });
    let remote = remote_for(&stub, stub.config("fullfold"));

    let head1 = sample_head(1);
    let ref1 = remote.put_head(None, &head1).unwrap();
    assert_eq!(ref1.token.as_deref(), Some("\"etag-1\""), "PUT 响应强 ETag 原样保留");
    let fetched = remote.get_head().unwrap().unwrap();
    assert_eq!(fetched.head, head1);
    assert_eq!(
        fetched.token.as_deref(),
        Some("\"etag-1\""),
        "GET 弱 ETag 应去掉 W/ 前缀"
    );

    let head2 = sample_head(2);
    let ref2 = remote.put_head(Some(&fetched), &head2).unwrap();
    assert_eq!(ref2.head, head2);
    assert_eq!(remote.get_head().unwrap().unwrap().head, head2);

    // 旧状态或自定义 token 即使仍带弱前缀，发送 If-Match 前也要归一化。
    let stale_weak = fullfold_core::sync::HeadRef {
        head: head2.clone(),
        token: Some("  w/\"etag-2\" ".to_string()),
    };
    let head3 = sample_head(3);
    remote.put_head(Some(&stale_weak), &head3).unwrap();
    assert_eq!(remote.get_head().unwrap().unwrap().head, head3);

    let requests = stub.requests();
    let if_match_headers: Vec<&String> = requests
        .iter()
        .filter(|r| r.method == "PUT" && r.target.ends_with("/head.json"))
        .filter_map(|r| r.headers.get("if-match"))
        .collect();
    assert_eq!(if_match_headers.len(), 2);
    for value in &if_match_headers {
        assert!(
            !value.to_ascii_uppercase().starts_with("W/"),
            "If-Match 不得携带弱 ETag 前缀: {value}"
        );
        assert!(value.starts_with('"') && value.ends_with('"'), "{value}");
    }
    assert_eq!(if_match_headers[0], "\"etag-1\"");
    assert_eq!(if_match_headers[1], "\"etag-2\"");
    assert!(requests.iter().all(|r| r
        .headers
        .get("if-match")
        .is_none_or(|value| !value.to_ascii_uppercase().starts_with("W/"))));
    assert_signed_requests(&requests);
}

#[test]
fn sync_s3_error_classification_and_integrity() {
    // 读探测 403 InvalidAccessKeyId → Auth
    let auth_stub = Stub::start(StubConfig {
        list_error: Some((403, "InvalidAccessKeyId".into())),
        ..StubConfig::default()
    });
    let auth_remote = remote_for(&auth_stub, auth_stub.config("fullfold"));
    assert_eq!(
        auth_remote.test_connection().unwrap_err().kind,
        RemoteErrorKind::Auth
    );
    assert_eq!(
        auth_remote.test_connection().unwrap_err().human_message(),
        "密钥不对，请核对 Access Key ID 和 Secret Key。"
    );

    // 读探测 403 AccessDenied → Permission
    let denied_stub = Stub::start(StubConfig {
        list_error: Some((403, "AccessDenied".into())),
        ..StubConfig::default()
    });
    let denied_remote = remote_for(&denied_stub, denied_stub.config("fullfold"));
    assert_eq!(
        denied_remote.test_connection().unwrap_err().kind,
        RemoteErrorKind::Permission
    );

    // 读探测 404 NoSuchBucket → BucketNotFound
    let missing_stub = Stub::start(StubConfig {
        list_error: Some((404, "NoSuchBucket".into())),
        ..StubConfig::default()
    });
    let missing_remote = remote_for(&missing_stub, missing_stub.config("fullfold"));
    let err = missing_remote.test_connection().unwrap_err();
    assert_eq!(err.kind, RemoteErrorKind::BucketNotFound);
    assert_eq!(err.human_message(), "找不到存储桶，请核对名称和区域。");

    // 写探测 403 → Permission
    let readonly_stub = Stub::start(StubConfig {
        put_object_error: Some((403, "AccessDenied".into())),
        ..StubConfig::default()
    });
    let readonly_remote = remote_for(&readonly_stub, readonly_stub.config("fullfold"));
    let err = readonly_remote.test_connection().unwrap_err();
    assert_eq!(err.kind, RemoteErrorKind::Permission);
    assert_eq!(err.human_message(), "无法写入，请检查存储桶权限。");

    // 503 SlowDown + Retry-After → RateLimited(7s)
    let limited_stub = Stub::start(StubConfig {
        list_error: Some((503, "SlowDown".into())),
        ..StubConfig::default()
    });
    let limited_remote = remote_for(&limited_stub, limited_stub.config("fullfold"));
    // 裸 503（无 S3 XML 错误码）+ Retry-After：不能丢 Retry-After
    limited_stub.push_override("GET", "list-type=2", 503, vec![("Retry-After", "7")], vec![]);
    let err = limited_remote.test_connection().unwrap_err();
    assert!(err.is_retryable());
    assert_eq!(err.retry_after(), Some(Duration::from_secs(7)));
    assert!(matches!(
        err.kind,
        RemoteErrorKind::RateLimited {
            retry_after: Some(delay)
        } if delay == Duration::from_secs(7)
    ));

    // 裸 429（空体）+ Retry-After
    limited_stub.push_override("GET", "list-type=2", 429, vec![("Retry-After", "3")], vec![]);
    let err = limited_remote.test_connection().unwrap_err();
    assert!(err.is_retryable());
    assert_eq!(err.retry_after(), Some(Duration::from_secs(3)));
    assert!(matches!(
        err.kind,
        RemoteErrorKind::RateLimited {
            retry_after: Some(delay)
        } if delay == Duration::from_secs(3)
    ));

    // 读回内容与键哈希不一致 → Protocol
    let stub = Stub::start(StubConfig::default());
    let remote = remote_for(&stub, stub.config("fullfold"));
    let payload = b"original";
    let key = ObjectKey::Blob(sha256_hex(payload));
    stub.put_raw(&format!("/my-bucket/fullfold/{}", key.relative_path()), b"tampered");
    assert!(matches!(
        remote.get_object(&key).unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));

    // 连接被直接关闭 → Network（accept 循环同样兼容 Windows 瞬时错误与继承非阻塞属性）
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let join = {
        let stop = stop.clone();
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        drop(stream);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(error) if is_transient_accept_error(&error) => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(10)),
                }
            }
        })
    };
    let dead = S3Remote::with_agent(
        S3Config::new(
            format!("http://{addr}"),
            "my-bucket",
            "alice-access",
            "alice-secret",
        ),
        direct_agent(),
    )
    .unwrap();
    let err = dead.test_connection().unwrap_err();
    assert_eq!(err.kind, RemoteErrorKind::Network);
    assert_eq!(err.human_message(), "网络不通，请检查 Endpoint 地址。");
    stop.store(true, Ordering::SeqCst);
    let _ = join.join();
}

#[test]
fn sync_s3_get_head_rejects_corrupt_json() {
    let stub = Stub::start(StubConfig::default());
    let remote = remote_for(&stub, stub.config("fullfold"));
    stub.put_raw("/my-bucket/fullfold/head.json", b"{not-json");
    assert!(matches!(
        remote.get_head().unwrap_err().kind,
        RemoteErrorKind::Protocol(_)
    ));
}

#[test]
fn sync_s3_loopback_default_agent_bypasses_process_proxy() {
    // 默认构造（非注入 Agent）必须对回环 endpoint 强制直连：即使宿主机设置了
    // HTTP(S)_PROXY，请求也不能被转发到外部代理端口。
    let stub = Stub::start(StubConfig::default());
    let remote = S3Remote::new(stub.config("fullfold")).expect("构造 S3Remote");
    assert!(remote.get_head().expect("get_head").is_none());
    assert_eq!(stub.requests().len(), 1);
}

// ---------------------------------------------------------------- 真机 MinIO（默认忽略）

#[test]
#[ignore = "需要 FULLFOLD_S3_TEST_ENDPOINT/BUCKET/ACCESS_KEY/SECRET 指向测试桶"]
fn sync_s3_minio_real_backend_roundtrip() {
    let read_env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let (Some(endpoint), Some(bucket), Some(access_key), Some(secret)) = (
        read_env("FULLFOLD_S3_TEST_ENDPOINT"),
        read_env("FULLFOLD_S3_TEST_BUCKET"),
        read_env("FULLFOLD_S3_TEST_ACCESS_KEY"),
        read_env("FULLFOLD_S3_TEST_SECRET"),
    ) else {
        eprintln!("跳过 MinIO 真机测试：缺少 FULLFOLD_S3_TEST_* 环境变量");
        return;
    };
    let region = read_env("FULLFOLD_S3_TEST_REGION").unwrap_or_else(|| "auto".to_string());
    let prefix = format!("fullfold-m1a-test-{}", std::process::id());
    let config = S3Config::new(endpoint, bucket, access_key, secret)
        .with_region(region)
        .with_prefix(prefix);
    let remote = S3Remote::new(config).expect("构造真机 S3Remote");

    remote.test_connection().expect("test_connection");
    let payload = b"fullfold minio roundtrip payload";
    let blob = ObjectKey::Blob(sha256_hex(payload));
    remote.put_object(&blob, payload).expect("put_object");
    assert!(remote.object_exists(&blob).expect("object_exists"));
    assert_eq!(remote.get_object(&blob).expect("get_object").as_deref(), Some(payload.as_slice()));
    remote.delete_object(&blob).expect("delete_object");
    assert!(!remote.object_exists(&blob).expect("object_exists after delete"));

    let base = remote.get_head().expect("get_head");
    let first = sample_head(
        base.as_ref().map(|head| head.head.seq + 1).unwrap_or(1),
    );
    let initial = remote.put_head(base.as_ref(), &first).expect("put_head");
    assert_eq!(remote.get_head().unwrap().unwrap().head, first);
    let stale = remote.put_head(base.as_ref(), &sample_head(first.seq + 1));
    assert!(matches!(
        stale.unwrap_err().kind,
        RemoteErrorKind::Conflict { .. }
    ));
    let next = sample_head(first.seq + 1);
    let recovered = remote
        .put_head(Some(&initial), &next)
        .expect("冲突后按最新 token 重试");
    assert_eq!(recovered.head, next);
    assert_eq!(remote.get_head().unwrap().unwrap().head, next);
    eprintln!(
        "MinIO 真机测试完成：prefix={} 仍保留可变 head.json 与 0 字节探测已清理",
        remote.config().prefix
    );
}

// ---------------------------------------------------------------- 只读连接探测

#[test]
fn sync_s3_readonly_probe_uses_only_read_requests() {
    // 空库：列桶 200 + head.json 404 → 成功，且全程无写请求。
    let stub = Stub::start(StubConfig::default());
    let remote = remote_for(&stub, stub.config("fullfold"));
    remote.test_connection_readonly().unwrap();
    let requests = stub.requests();
    assert!(requests
        .iter()
        .any(|r| r.method == "GET" && r.target.ends_with("list-type=2&max-keys=0")));
    assert!(requests
        .iter()
        .any(|r| r.method == "GET" && r.target.ends_with(&format!("/{HEAD_FILE_NAME}"))));
    assert!(requests
        .iter()
        .all(|r| matches!(r.method.as_str(), "GET" | "HEAD")));
    assert!(!requests
        .iter()
        .any(|r| matches!(r.method.as_str(), "PUT" | "DELETE")));
    assert!(!requests
        .iter()
        .any(|r| r.target.contains(".fullfold-probe-")));
    assert!(stub.state.lock().unwrap().objects.is_empty());
    assert_signed_requests(&requests);

    // 已有合法 head.json：只读读取并解析。
    let with_head = Stub::start(StubConfig::default());
    let head = sample_head(1);
    with_head.put_raw(
        &format!("/my-bucket/fullfold/{HEAD_FILE_NAME}"),
        &head.to_json_bytes(),
    );
    let remote = remote_for(&with_head, with_head.config("fullfold"));
    remote.test_connection_readonly().unwrap();
    assert!(with_head
        .requests()
        .iter()
        .all(|r| r.method == "GET" && !r.target.contains(".fullfold-probe-")));

    // head.json 403 AccessDenied → Permission，不当作成功。
    let denied = Stub::start(StubConfig::default());
    denied.push_override(
        "GET",
        &format!("/{HEAD_FILE_NAME}"),
        403,
        vec![],
        xml_error("AccessDenied"),
    );
    let remote = remote_for(&denied, denied.config("fullfold"));
    assert_eq!(
        remote.test_connection_readonly().unwrap_err().kind,
        RemoteErrorKind::Permission
    );
    assert!(denied
        .requests()
        .iter()
        .any(|r| r.method == "GET" && r.target.ends_with(&format!("/{HEAD_FILE_NAME}"))));

    // head.json 401（无错误码）→ Auth。
    let unauthorized = Stub::start(StubConfig::default());
    unauthorized.push_override(
        "GET",
        &format!("/{HEAD_FILE_NAME}"),
        401,
        vec![],
        vec![],
    );
    let remote = remote_for(&unauthorized, unauthorized.config("fullfold"));
    assert_eq!(
        remote.test_connection_readonly().unwrap_err().kind,
        RemoteErrorKind::Auth
    );

    // 原写探测行为保留：test_connection 仍写入并清理探针。
    let legacy = Stub::start(StubConfig::default());
    let remote = remote_for(&legacy, legacy.config("fullfold"));
    remote.test_connection().unwrap();
    let legacy_requests = legacy.requests();
    assert!(legacy_requests
        .iter()
        .any(|r| r.method == "PUT" && r.target.contains(".fullfold-probe-")));
    assert!(legacy_requests
        .iter()
        .any(|r| r.method == "DELETE" && r.target.contains(".fullfold-probe-")));
    assert!(legacy.state.lock().unwrap().objects.is_empty());
}
