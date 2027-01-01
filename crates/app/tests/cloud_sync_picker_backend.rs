//! 云同步选库/新建/受限回退的本机回环定向回归（WebDAV 与 S3 合成样本，不访问真实云）。

#![cfg(not(target_family = "wasm"))]

mod cloud_dav_mock;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cloud_dav_mock::MockDav;
use fullfold_core::{
    Backend, CaptureKind, CapturePayload, CaptureSource, CloudSyncAction, CloudSyncDirectoryState,
    CloudSyncProvider, CloudSyncTarget, Fullfold, ImportSource,
};

fn png_bytes(seed: u8) -> Vec<u8> {
    // 最小合法 PNG，避免依赖图像编码器；不同 seed 在文件名和条目 id 上区分两库。
    let _ = seed;
    let bytes = base64_decode(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==",
    );
    bytes
}

fn base64_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for ch in text.bytes() {
        let value = match ch {
            b'A'..=b'Z' => (ch - b'A') as u32,
            b'a'..=b'z' => (ch - b'a' + 26) as u32,
            b'0'..=b'9' => (ch - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            b'=' => continue,
            _ => continue,
        };
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    out
}

fn open_lib(root: &std::path::Path, install: &str) -> Fullfold {
    Fullfold::open_with_sync_install_id(root, install).unwrap()
}

fn import_one(lib: &Fullfold, name: &str) -> String {
    lib.import(
        vec![ImportSource::Bytes {
            bytes: png_bytes(1),
            filename: name.to_string(),
        }],
        &mut |_| {},
    )
    .unwrap()
    .imported_ids[0]
        .clone()
}

fn article_payload(markdown: &str, title: &str) -> CapturePayload {
    let html = format!("<!doctype html><html><body><p>{markdown}</p></body></html>");
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/picker".to_string(),
            title: title.to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        article: Some(fullfold_core::CaptureArticle {
            markdown: markdown.to_string(),
            html,
            text: markdown.to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            quote_avatars: Vec::new(),
            require_all_images: false,
        }),
        tags: vec!["picker".to_string()],
        ..Default::default()
    }
}

fn dav_target(url: &str, prefix: &str) -> CloudSyncTarget {
    CloudSyncTarget {
        provider: CloudSyncProvider::WebDav,
        endpoint: url.to_string(),
        bucket: String::new(),
        region: "auto".into(),
        prefix: prefix.to_string(),
        path_style: None,
        username: "alice".to_string(),
        secret: "example-secret".to_string(),
        session_token: None,
    }
}

fn s3_target(endpoint: &str, prefix: &str) -> CloudSyncTarget {
    CloudSyncTarget {
        provider: CloudSyncProvider::S3,
        endpoint: endpoint.to_string(),
        bucket: "bucket".to_string(),
        region: "auto".into(),
        prefix: prefix.to_string(),
        path_style: None,
        username: "alice-access".to_string(),
        secret: "example-secret".to_string(),
        session_token: None,
    }
}

fn run_action(
    lib: &Fullfold,
    target: &CloudSyncTarget,
    action: CloudSyncAction,
) -> fullfold_core::Result<fullfold_core::CloudSyncSummary> {
    let cancel = AtomicBool::new(false);
    lib.cloud_sync_run(target, action, &cancel, &mut |_| {})
}

fn list_libraries(
    lib: &Fullfold,
    target: &CloudSyncTarget,
    scope: &str,
) -> fullfold_core::Result<fullfold_core::CloudSyncLibraryList> {
    let cancel = Arc::new(AtomicBool::new(false));
    lib.cloud_sync_list_libraries(target, scope, &cancel)
}

fn create_remote_library(
    tmp: &tempfile::TempDir,
    name: &str,
    target: &CloudSyncTarget,
) -> (String, String) {
    let lib = open_lib(&tmp.path().join(name), &format!("install-{name}"));
    let item_id = import_one(&lib, &format!("{name}.png"));
    run_action(&lib, target, CloudSyncAction::Create).unwrap();
    (lib.info().id, item_id)
}

fn header_id(body: &[u8]) -> String {
    serde_json::from_slice::<serde_json::Value>(body).unwrap()["library_id"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn webdav_picker_two_real_libraries_join_only_selected_and_new_create_is_zero_write_before_confirm()
{
    let tmp = tempfile::tempdir().unwrap();
    let server = MockDav::start();
    let alpha = dav_target(&server.base_url(), "Alpha");
    let beta = dav_target(&server.base_url(), "Beta");
    let (alpha_id, _) = create_remote_library(&tmp, "alpha_source", &alpha);
    let (beta_id, _) = create_remote_library(&tmp, "beta_source", &beta);

    // 普通文件/目录、无效库头，以及旧根库与同名子目录（名称相同、实际位置不同）。
    server.insert_raw("noise/readme.txt", b"ordinary file");
    server.create_dir("empty_folder");
    server.insert_raw(
        "Broken/library.json",
        br#"{"protocol":99,"library_id":"bad"}"#,
    );
    server.insert_raw("library.json", br#"{"protocol":2,"library_id":"lib_root"}"#);
    server.insert_raw(
        "dav/library.json",
        br#"{"protocol":2,"library_id":"lib_nested"}"#,
    );
    let selected_id = beta_id.clone();

    let base = dav_target(&server.base_url(), "Fullfold");
    let reader = open_lib(&tmp.path().join("picker_reader"), "install-picker-reader");
    let before_list = server.snapshot();
    let before_requests = server.requests().len();
    let list = list_libraries(&reader, &base, "").unwrap();
    let after_list_requests = server.requests();
    assert!(
        after_list_requests[before_requests..]
            .iter()
            .all(|(method, _)| method == "PROPFIND" || method == "GET"),
        "只读发现不得写入：{:?}",
        &after_list_requests[before_requests..]
    );
    assert_eq!(server.snapshot(), before_list, "列表不得改动远端");
    assert!(!list.truncated);

    let names: Vec<_> = list.libraries.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"Alpha"), "{names:?}");
    assert!(names.contains(&"Beta"), "{names:?}");
    assert!(!names.contains(&"noise"), "{names:?}");
    assert!(!names.contains(&"empty_folder"), "{names:?}");
    assert!(!names.contains(&"Broken"), "{names:?}");

    let alpha_entry = list.libraries.iter().find(|e| e.name == "Alpha").unwrap();
    assert_eq!(alpha_entry.location, "Alpha");
    assert_eq!(alpha_entry.library_id, alpha_id);
    let beta_entry = list.libraries.iter().find(|e| e.name == "Beta").unwrap();
    assert_eq!(beta_entry.location, "Beta");
    assert_eq!(beta_entry.library_id, selected_id);
    let same_name: Vec<_> = list
        .libraries
        .iter()
        .filter(|e| e.name == "dav")
        .map(|e| (e.location.as_str(), e.library_id.as_str()))
        .collect();
    assert!(same_name.contains(&("", "lib_root")), "{same_name:?}");
    assert!(same_name.contains(&("dav", "lib_nested")), "{same_name:?}");

    // 旧 direct-root 云库：空前缀位置可精确检查并供空库加入。
    let root_target = dav_target(&server.base_url(), "");
    let root_inspect = reader.cloud_sync_inspect(&root_target).unwrap();
    assert_eq!(
        root_inspect.directory,
        CloudSyncDirectoryState::LibraryExists
    );
    assert_eq!(root_inspect.library_id.as_deref(), Some("lib_root"));
    let root_joiner = open_lib(
        &tmp.path().join("webdav_root_joiner"),
        "install-webdav-root-joiner",
    );
    let root_joined = run_action(&root_joiner, &root_target, CloudSyncAction::Join).unwrap();
    assert_eq!(root_joined.status.library_id.as_deref(), Some("lib_root"));
    assert_eq!(root_joiner.info().id, "lib_root");
    assert_eq!(
        server.get_raw("library.json").as_deref(),
        Some(&br#"{"protocol":2,"library_id":"lib_root"}"#[..])
    );

    // 选中 Beta：精确目标检查只接受 Beta 的真实库身份。
    let picked = dav_target(&server.base_url(), &beta_entry.location);
    let inspection = reader.cloud_sync_inspect(&picked).unwrap();
    assert_eq!(inspection.directory, CloudSyncDirectoryState::LibraryExists);
    assert_eq!(inspection.library_id.as_deref(), Some(selected_id.as_str()));

    let before_join = server.snapshot();
    let before_join_requests = server.requests().len();
    let empty = open_lib(&tmp.path().join("webdav_joiner"), "install-webdav-joiner");
    let joined = run_action(&empty, &picked, CloudSyncAction::Join).unwrap();
    assert_eq!(
        joined.status.library_id.as_deref(),
        Some(selected_id.as_str())
    );
    assert_eq!(empty.info().id, selected_id);
    let after_join = server.snapshot();
    for (key, value) in &before_join {
        if key.starts_with("Alpha/") || key.starts_with("noise/") {
            assert_eq!(
                after_join.get(key),
                Some(value),
                "其他远端库/普通文件不得被改动"
            );
        }
    }
    assert_eq!(
        after_join.get("Beta/library.json"),
        before_join.get("Beta/library.json"),
        "Beta 原库头与目录名保持不变"
    );
    let post_join = list_libraries(&reader, &base, "").unwrap();
    assert!(
        post_join
            .libraries
            .iter()
            .any(|e| e.name == "Beta" && e.location == "Beta")
    );
    let join_requests = &server.requests()[before_join_requests..];
    assert!(
        join_requests
            .iter()
            .all(|(method, _)| method == "GET" || method == "PROPFIND"),
        "空库加入只读不应写远端：{join_requests:?}"
    );

    // 新建前只读检查零写入；确认后只写当前本地库到新位置。
    let creator = open_lib(&tmp.path().join("webdav_creator"), "install-webdav-creator");
    let creator_item = article_payload("# 当前库\n\n只应上传这一份。", "当前库正文");
    let creator_item_id = creator
        .save_capture(&creator_item, &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    let generated = dav_target(&server.base_url(), "creator-new");
    let before_create = server.snapshot();
    let before_create_requests = server.requests().len();
    let inspect_empty = creator.cloud_sync_inspect(&generated).unwrap();
    assert!(matches!(
        inspect_empty.directory,
        CloudSyncDirectoryState::Empty | CloudSyncDirectoryState::Missing
    ));
    let read_only_requests = &server.requests()[before_create_requests..];
    assert!(
        read_only_requests
            .iter()
            .all(|(method, _)| method == "PROPFIND" || method == "GET"),
        "新建确认前不得 MKCOL/PUT：{read_only_requests:?}"
    );
    assert_eq!(server.snapshot(), before_create);

    let created = run_action(&creator, &generated, CloudSyncAction::Create).unwrap();
    assert_eq!(
        created.status.library_id.as_deref(),
        Some(creator.info().id.as_str())
    );
    let after_create = server.snapshot();
    for (key, value) in &before_create {
        if !key.starts_with("creator-new/") {
            assert_eq!(
                after_create.get(key),
                Some(value),
                "既有远端内容不得被覆盖：{key}"
            );
        }
    }
    assert!(after_create.keys().any(|k| k.starts_with("creator-new/")));
    assert_eq!(
        header_id(after_create.get("creator-new/library.json").unwrap()),
        creator.info().id
    );
    assert!(
        after_create
            .values()
            .any(|body| String::from_utf8_lossy(body).contains(&creator_item_id)),
        "当前库条目应被上传"
    );
    let beta_blob = after_create.get("Beta/library.json").unwrap();
    assert!(!beta_blob.is_empty());

    // 重复位置新建在确认前/外部调用都必须拒绝且不覆盖。
    let duplicate_before = server.snapshot();
    let err = run_action(
        &creator,
        &dav_target(&server.base_url(), "Beta"),
        CloudSyncAction::Create,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("云端图库") || err.contains("已有"), "{err}");
    assert_eq!(server.snapshot(), duplicate_before, "重复新建不得覆盖 Beta");

    // 权限受限：子目录库头 403 只标记未列全；根不可列举时明确报错而不是空库；精确位置仍可检查。
    server.deny_prefix("Beta", 403);
    let partial = list_libraries(&reader, &base, "").unwrap();
    assert!(partial.truncated, "子目录无权限必须标记未列全");
    assert!(!partial.libraries.iter().any(|e| e.name == "Beta"));
    assert!(partial.libraries.iter().any(|e| e.name == "Alpha"));

    let exact = open_lib(&tmp.path().join("webdav_exact"), "install-webdav-exact");
    let exact_inspect = exact
        .cloud_sync_inspect(&dav_target(&server.base_url(), "Alpha"))
        .unwrap();
    assert_eq!(
        exact_inspect.directory,
        CloudSyncDirectoryState::LibraryExists
    );
    assert_eq!(exact_inspect.library_id.as_deref(), Some(alpha_id.as_str()));

    server.deny_exact("", 403);
    let non_enum = list_libraries(&reader, &base, "").unwrap_err();
    let kind = fullfold_core::classify_cloud_sync_error(&non_enum);
    assert_eq!(kind, fullfold_core::CloudSyncErrorKind::PermissionDenied);
    let exact_after_deny = exact
        .cloud_sync_inspect(&dav_target(&server.base_url(), "Alpha"))
        .unwrap();
    assert_eq!(
        exact_after_deny.library_id.as_deref(),
        Some(alpha_id.as_str())
    );
}

#[derive(Clone)]
struct S3Object {
    body: Vec<u8>,
    etag: String,
}

struct S3State {
    objects: BTreeMap<String, S3Object>,
    version: u64,
    requests: Vec<(String, String)>,
    deny_list: bool,
    denied_get_prefixes: BTreeSet<String>,
    page_size: Option<usize>,
}

struct MockS3 {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<S3State>>,
    handle: Option<JoinHandle<()>>,
}

impl MockS3 {
    fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(S3State {
            objects: BTreeMap::new(),
            version: 0,
            requests: Vec::new(),
            deny_list: false,
            denied_get_prefixes: BTreeSet::new(),
            page_size: None,
        }));
        let thread_stop = stop.clone();
        let thread_state = state.clone();
        let handle = thread::spawn(move || {
            while !thread_stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                        if let Some(request) = read_http(&mut stream) {
                            let response = handle_s3(&request, &thread_state);
                            write_http(&mut stream, &response);
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            stop,
            state,
            handle: Some(handle),
        }
    }

    fn endpoint(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn put_raw(&self, key: &str, body: &[u8]) {
        let mut state = self.state.lock().unwrap();
        state.version += 1;
        let etag = format!("\"v{}\"", state.version);
        state.objects.insert(
            key.to_string(),
            S3Object {
                body: body.to_vec(),
                etag,
            },
        );
    }

    fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        self.state
            .lock()
            .unwrap()
            .objects
            .iter()
            .map(|(k, v)| (k.clone(), v.body.clone()))
            .collect()
    }

    fn requests_from(&self, start: usize) -> Vec<(String, String)> {
        self.state.lock().unwrap().requests[start..].to_vec()
    }

    fn request_count(&self) -> usize {
        self.state.lock().unwrap().requests.len()
    }

    fn set_deny_list(&self, deny: bool) {
        self.state.lock().unwrap().deny_list = deny;
    }

    fn deny_get_prefix(&self, prefix: &str) {
        self.state
            .lock()
            .unwrap()
            .denied_get_prefixes
            .insert(prefix.to_string());
    }

    fn set_page_size(&self, size: usize) {
        self.state.lock().unwrap().page_size = Some(size);
    }
}

impl Drop for MockS3 {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

struct HttpRequest {
    method: String,
    target: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn read_http(stream: &mut TcpStream) -> Option<HttpRequest> {
    let mut buffer = Vec::new();
    let mut temp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        let read = stream.read(&mut temp).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&temp[..read]);
        if buffer.len() > 1024 * 1024 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut parts = lines.next()?.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let length = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buffer[header_end + 4..].to_vec();
    while body.len() < length {
        let read = stream.read(&mut temp).ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&temp[..read]);
    }
    body.truncate(length);
    Some(HttpRequest {
        method,
        target,
        headers,
        body,
    })
}

fn write_http(stream: &mut TcpStream, response: &HttpResponse) {
    let mut out = format!(
        "HTTP/1.1 {} Mock\r\nConnection: close\r\nContent-Length: {}\r\n",
        response.status,
        response.body.len()
    );
    for (name, value) in &response.headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    let _ = stream.write_all(out.as_bytes());
    let _ = stream.write_all(&response.body);
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(value) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query(query: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(percent_decode(key), percent_decode(value));
    }
    out
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn s3_error(status: u16, code: &str) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![("Content-Type".into(), "application/xml".into())],
        body: format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Error><Code>{code}</Code></Error>"
        )
        .into_bytes(),
    }
}

fn handle_s3(request: &HttpRequest, shared: &Arc<Mutex<S3State>>) -> HttpResponse {
    let mut state = shared.lock().unwrap();
    state
        .requests
        .push((request.method.clone(), request.target.clone()));
    let (path, query_text) = request
        .target
        .split_once('?')
        .unwrap_or((request.target.as_str(), ""));
    let query = parse_query(query_text);
    let decoded_path = percent_decode(path);
    let key = decoded_path
        .strip_prefix("/bucket/")
        .unwrap_or("")
        .to_string();
    match request.method.as_str() {
        "GET" if query.get("list-type").map(String::as_str) == Some("2") => {
            if state.deny_list {
                return s3_error(403, "AccessDenied");
            }
            let prefix = query.get("prefix").cloned().unwrap_or_default();
            let delimiter = query.get("delimiter").cloned();
            let max_keys = query.get("max-keys").and_then(|v| v.parse::<usize>().ok());
            if max_keys == Some(0) {
                return HttpResponse {
                    status: 200,
                    headers: vec![("Content-Type".into(), "application/xml".into())],
                    body: b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Name>bucket</Name><Prefix></Prefix><IsTruncated>false</IsTruncated></ListBucketResult>".to_vec(),
                };
            }
            let mut common: BTreeSet<String> = BTreeSet::new();
            let mut contents: Vec<String> = Vec::new();
            for object_key in state.objects.keys() {
                if object_key == &prefix || !object_key.starts_with(&prefix) {
                    continue;
                }
                let rest = &object_key[prefix.len()..];
                if rest.is_empty() {
                    continue;
                }
                if delimiter.as_deref() == Some("/") {
                    if let Some((first, _)) = rest.split_once('/') {
                        common.insert(format!("{prefix}{first}/"));
                        continue;
                    }
                }
                contents.push(object_key.clone());
            }
            let mut items: Vec<(bool, String)> = Vec::new();
            for prefix_item in &common {
                items.push((true, prefix_item.clone()));
            }
            for key_item in contents {
                items.push((false, key_item));
            }
            let start = query
                .get("continuation-token")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0);
            let page_limit = state.page_size.unwrap_or(usize::MAX);
            let limit = max_keys.map(|m| m.min(page_limit)).unwrap_or(page_limit);
            let end = (start + limit).min(items.len());
            let page = if start >= items.len() {
                &[][..]
            } else {
                &items[start..end]
            };
            let truncated = end < items.len();
            let mut body = String::from(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">",
            );
            body.push_str(&format!(
                "<Name>bucket</Name><Prefix>{}</Prefix>",
                xml_escape(&prefix)
            ));
            body.push_str(&format!(
                "<KeyCount>{}</KeyCount><IsTruncated>{}</IsTruncated>",
                page.len(),
                if truncated { "true" } else { "false" }
            ));
            if truncated {
                body.push_str(&format!(
                    "<NextContinuationToken>{end}</NextContinuationToken>"
                ));
            }
            for (is_prefix, value) in page {
                if *is_prefix {
                    body.push_str(&format!(
                        "<CommonPrefixes><Prefix>{}</Prefix></CommonPrefixes>",
                        xml_escape(value)
                    ));
                } else if let Some(obj) = state.objects.get(value) {
                    body.push_str(&format!(
                        "<Contents><Key>{}</Key><Size>{}</Size><ETag>{}</ETag></Contents>",
                        xml_escape(value),
                        obj.body.len(),
                        xml_escape(&obj.etag)
                    ));
                }
            }
            body.push_str("</ListBucketResult>");
            HttpResponse {
                status: 200,
                headers: vec![("Content-Type".into(), "application/xml".into())],
                body: body.into_bytes(),
            }
        }
        "GET" => {
            if state.denied_get_prefixes.iter().any(|prefix| {
                key == *prefix
                    || key.starts_with(&format!("{prefix}/"))
                    || key == format!("{prefix}/library.json")
            }) {
                return s3_error(403, "AccessDenied");
            }
            match state.objects.get(&key) {
                Some(obj) => HttpResponse {
                    status: 200,
                    headers: vec![("ETag".into(), obj.etag.clone())],
                    body: obj.body.clone(),
                },
                None => s3_error(404, "NoSuchKey"),
            }
        }
        "PUT" => {
            if request.headers.get("if-none-match").map(String::as_str) == Some("*")
                && state.objects.contains_key(&key)
            {
                return s3_error(412, "PreconditionFailed");
            }
            if let Some(expected) = request.headers.get("if-match") {
                let matches = state
                    .objects
                    .get(&key)
                    .is_some_and(|obj| obj.etag == *expected);
                if !matches {
                    return s3_error(412, "PreconditionFailed");
                }
            }
            let existed = state.objects.contains_key(&key);
            state.version += 1;
            let etag = format!("\"v{}\"", state.version);
            state.objects.insert(
                key,
                S3Object {
                    body: request.body.clone(),
                    etag: etag.clone(),
                },
            );
            HttpResponse {
                status: if existed { 204 } else { 201 },
                headers: vec![("ETag".into(), etag)],
                body: Vec::new(),
            }
        }
        _ => s3_error(405, "MethodNotAllowed"),
    }
}

#[test]
fn s3_picker_two_real_libraries_join_only_selected_and_empty_prefix_keeps_legacy_default() {
    let tmp = tempfile::tempdir().unwrap();
    let server = MockS3::start();
    let endpoint = server.endpoint();
    let alpha = s3_target(&endpoint, "Alpha");
    let beta = s3_target(&endpoint, "Beta");
    let (alpha_id, _) = create_remote_library(&tmp, "s3_alpha", &alpha);
    let (beta_id, beta_item) = create_remote_library(&tmp, "s3_beta", &beta);
    server.put_raw("noise/readme.txt", b"ordinary");
    server.put_raw(
        "Broken/library.json",
        br#"{"protocol":99,"library_id":"bad"}"#,
    );
    server.put_raw(
        "library.json",
        br#"{"protocol":2,"library_id":"lib_bucket_root"}"#,
    );
    let selected_id = beta_id.clone();

    let reader = open_lib(&tmp.path().join("s3_reader"), "install-s3-reader");
    let base = s3_target(&endpoint, "Fullfold");
    // 连接测试也走产品入口且只读。
    reader.cloud_sync_test(&base).unwrap();
    let before_list = server.snapshot();
    let before_requests = server.request_count();
    let list = list_libraries(&reader, &base, "").unwrap();
    let list_requests = server.requests_from(before_requests);
    assert!(
        list_requests.iter().all(|(method, _)| method == "GET"),
        "S3 只读发现不得写入：{list_requests:?}"
    );
    assert_eq!(server.snapshot(), before_list);
    assert!(!list.truncated);
    let names: Vec<_> = list.libraries.iter().map(|e| e.name.as_str()).collect();
    assert!(
        names.contains(&"Alpha") && names.contains(&"Beta"),
        "{names:?}"
    );
    assert!(!names.contains(&"noise"));
    assert!(!names.contains(&"Broken"));
    assert!(
        !names.contains(&"bucket"),
        "桶根 library.json 不得作为空前缀候选"
    );
    assert!(
        !list.libraries.iter().any(|e| e.location.is_empty()),
        "不得产生空前缀候选破坏旧默认语义"
    );
    let beta_entry = list.libraries.iter().find(|e| e.name == "Beta").unwrap();
    assert_eq!(beta_entry.location, "Beta");
    assert_eq!(beta_entry.library_id, selected_id);
    let alpha_entry = list.libraries.iter().find(|e| e.name == "Alpha").unwrap();
    assert_eq!(alpha_entry.library_id, alpha_id);

    let picked = s3_target(&endpoint, &beta_entry.location);
    let inspection = reader.cloud_sync_inspect(&picked).unwrap();
    assert_eq!(inspection.directory, CloudSyncDirectoryState::LibraryExists);
    assert_eq!(inspection.library_id.as_deref(), Some(selected_id.as_str()));

    let before_join = server.snapshot();
    let before_join_requests = server.request_count();
    let empty = open_lib(&tmp.path().join("s3_joiner"), "install-s3-joiner");
    let joined = run_action(&empty, &picked, CloudSyncAction::Join).unwrap();
    assert_eq!(
        joined.status.library_id.as_deref(),
        Some(selected_id.as_str())
    );
    assert_eq!(empty.info().id, selected_id);
    assert!(empty.item(&beta_item).is_ok());
    let after_join = server.snapshot();
    for (key, value) in &before_join {
        if key.starts_with("Alpha/") || key.starts_with("noise/") {
            assert_eq!(
                after_join.get(key),
                Some(value),
                "其他云端库/普通文件不得改动"
            );
        }
    }
    assert_eq!(
        after_join.get("Beta/library.json"),
        before_join.get("Beta/library.json")
    );
    let join_requests = server.requests_from(before_join_requests);
    assert!(
        join_requests.iter().all(|(method, _)| method == "GET"),
        "S3 空库加入只读：{join_requests:?}"
    );

    // 新建前只读检查零写入；确认后只写当前库到新前缀，且不覆盖旧位置。
    let creator = open_lib(&tmp.path().join("s3_creator"), "install-s3-creator");
    let creator_item = article_payload("# 当前 S3 库\n\n只应上传这一份。", "当前 S3 库正文");
    let creator_item_id = creator
        .save_capture(&creator_item, &mut |_| {})
        .unwrap()
        .items[0]
        .clone();
    let generated = s3_target(&endpoint, "s3-new");
    let before_create = server.snapshot();
    let before_create_requests = server.request_count();
    let empty_inspect = creator.cloud_sync_inspect(&generated).unwrap();
    assert!(matches!(
        empty_inspect.directory,
        CloudSyncDirectoryState::Empty | CloudSyncDirectoryState::Missing
    ));
    let read_only = server.requests_from(before_create_requests);
    assert!(
        read_only.iter().all(|(method, _)| method == "GET"),
        "{read_only:?}"
    );
    assert_eq!(server.snapshot(), before_create);
    let created = run_action(&creator, &generated, CloudSyncAction::Create).unwrap();
    assert_eq!(
        created.status.library_id.as_deref(),
        Some(creator.info().id.as_str())
    );
    let after_create = server.snapshot();
    for (key, value) in &before_create {
        if !key.starts_with("s3-new/") {
            assert_eq!(
                after_create.get(key),
                Some(value),
                "既有远端内容不得覆盖：{key}"
            );
        }
    }
    assert_eq!(
        header_id(after_create.get("s3-new/library.json").unwrap()),
        creator.info().id
    );
    assert!(
        after_create
            .values()
            .any(|body| String::from_utf8_lossy(body).contains(&creator_item_id)),
        "当前库应上传"
    );
    assert!(
        after_create
            .iter()
            .filter(|(key, _)| key.starts_with("s3-new/"))
            .all(|(_, body)| !String::from_utf8_lossy(body).contains(&beta_item)),
        "其他库条目不得被当作当前库上传"
    );

    // 重复位置新建失败且不覆盖。
    let duplicate_before = server.snapshot();
    let err = run_action(
        &creator,
        &s3_target(&endpoint, "Beta"),
        CloudSyncAction::Create,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("已有") || err.contains("占用"), "{err}");
    assert_eq!(server.snapshot(), duplicate_before);

    // 旧语义保持：空 prefix 仍走默认 Fullfold，而不是桶根。
    let legacy = open_lib(&tmp.path().join("s3_legacy"), "install-s3-legacy");
    let legacy_item = import_one(&legacy, "legacy.png");
    let _ = legacy_item;
    let legacy_target = s3_target(&endpoint, "");
    run_action(&legacy, &legacy_target, CloudSyncAction::Create).unwrap();
    let after_legacy = server.snapshot();
    assert!(after_legacy.contains_key("fullfold/library.json"));
    assert_eq!(
        header_id(after_legacy.get("library.json").unwrap()),
        "lib_bucket_root"
    );
    // 发现仍不把桶根库当候选。
    let list_after_legacy = list_libraries(&reader, &base, "").unwrap();
    assert!(
        list_after_legacy
            .libraries
            .iter()
            .all(|e| !e.location.is_empty())
    );

    // 受限：桶列表 403 明确报权限错误，不是空列表；精确前缀检查仍成功。
    let secret = s3_target(&endpoint, "Secret");
    let (secret_id, _) = create_remote_library(&tmp, "s3_secret", &secret);
    server.set_deny_list(true);
    let denied = list_libraries(&reader, &base, "").unwrap_err();
    assert_eq!(
        fullfold_core::classify_cloud_sync_error(&denied),
        fullfold_core::CloudSyncErrorKind::PermissionDenied
    );
    let exact = reader.cloud_sync_inspect(&secret).unwrap();
    assert_eq!(exact.directory, CloudSyncDirectoryState::LibraryExists);
    assert_eq!(exact.library_id.as_deref(), Some(secret_id.as_str()));

    // 局部子目录库头 403 => 保留其他结果并标记未列全。
    server.set_deny_list(false);
    server.deny_get_prefix("Beta");
    let partial = list_libraries(&reader, &base, "").unwrap();
    assert!(partial.truncated);
    assert!(!partial.libraries.iter().any(|e| e.name == "Beta"));
    assert!(partial.libraries.iter().any(|e| e.name == "Alpha"));

    // 分页超过上限：1 个库/页时 9 个候选只能列 8 页并标记未列全。
    server.deny_get_prefix("Never");
    for index in 0..9 {
        server.put_raw(
            &format!("Page{index}/library.json"),
            format!(r#"{{"protocol":2,"library_id":"lib_page_{index}"}}"#).as_bytes(),
        );
    }
    server.set_page_size(1);
    let paginated = list_libraries(&reader, &base, "").unwrap();
    assert!(paginated.truncated, "超过 8 页必须标记未列全");
}

#[test]
fn expected_library_id_rejects_swapped_remote_before_join_download_or_merge_staging() {
    let tmp = tempfile::tempdir().unwrap();
    let server = MockDav::start();
    let swap_target = dav_target(&server.base_url(), "Swap");
    let (b_id, _) = create_remote_library(&tmp, "swap_b_source", &swap_target);
    let c_target = dav_target(&server.base_url(), "SwapC");
    let (c_id, _) = create_remote_library(&tmp, "swap_c_source", &c_target);
    assert_ne!(b_id, c_id);

    // 确认的是 B（Swap），但执行前同一位置被替换成 C 的真实库头与文件。
    let c_files: Vec<(String, Vec<u8>)> = server
        .snapshot()
        .into_iter()
        .filter(|(key, _)| key.starts_with("SwapC/"))
        .collect();
    assert!(!c_files.is_empty());
    for (key, body) in &c_files {
        let rest = key.strip_prefix("SwapC/").unwrap();
        server.insert_raw(&format!("Swap/{rest}"), body);
    }

    let cancel = AtomicBool::new(false);
    let joiner = open_lib(&tmp.path().join("expected_join"), "install-expected-join");
    let original_id = joiner.info().id.clone();
    let err = joiner
        .cloud_sync_run_expected_library(
            &swap_target,
            CloudSyncAction::Join,
            Some(&b_id),
            &cancel,
            &mut |_| {},
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("云端图库已变化"), "{err}");
    assert_eq!(
        joiner.info().id,
        original_id,
        "校验失败不得改写本机图库身份"
    );
    assert!(
        !tmp.path()
            .join("expected_join/.fullfold/sync/state.db")
            .exists(),
        "校验失败不得准备本机同步状态"
    );
    assert_eq!(
        header_id(server.get_raw("Swap/library.json").unwrap().as_slice()),
        c_id
    );

    // 合并暂存同样在读取远端库头后、采用身份/准备暂存数据前拒绝。
    let source = open_lib(&tmp.path().join("merge_before_swap"), "install-merge-swap");
    import_one(&source, "keep.png");
    let source_id = source.info().id.clone();
    let dest = tmp.path().join("merge-swapped-dest");
    let err = source
        .cloud_sync_merge_preview_expected_library(
            &swap_target,
            &dest,
            "换库后合并",
            Some(&b_id),
            &cancel,
            &mut |_| {},
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("云端图库已变化"), "{err}");
    assert!(
        !dest.exists(),
        "被拒绝的合并暂存应清理干净，不留下 C 的本地身份"
    );
    assert_eq!(source.info().id, source_id);

    // 旧调用不传 expected 时保持原语义：直接加入未换库的 C 位置成功。
    let legacy_joiner = open_lib(&tmp.path().join("legacy_join"), "install-legacy-join");
    let summary = legacy_joiner
        .cloud_sync_run(&c_target, CloudSyncAction::Join, &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(summary.status.library_id.as_deref(), Some(c_id.as_str()));
    assert_eq!(legacy_joiner.info().id, c_id);
}
