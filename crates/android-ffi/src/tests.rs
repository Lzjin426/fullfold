use super::*;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const ITEM_0201: &str = "2026/2026-12/cap_01j9samp1e0000000000000201";
const ITEM_0202: &str = "2026/2026-12/cap_01j9samp1e0000000000000202";

fn item_0201_json() -> &'static [u8] {
    include_bytes!("../../../shared-mock/2026/2026-12/cap_01j9samp1e0000000000000201/item.json")
}
fn item_0202_json() -> &'static [u8] {
    include_bytes!("../../../shared-mock/2026/2026-12/cap_01j9samp1e0000000000000202/item.json")
}
fn original_0201_png() -> &'static [u8] {
    include_bytes!("../../../shared-mock/2026/2026-12/cap_01j9samp1e0000000000000201/files/original.png")
}
fn original_0202_jpg() -> &'static [u8] {
    include_bytes!("../../../shared-mock/2026/2026-12/cap_01j9samp1e0000000000000202/files/original.jpg")
}
fn library_json() -> &'static [u8] {
    include_bytes!("../../../shared-mock/.fullfold/library.json")
}

struct Fixture {
    routes: HashMap<String, Vec<u8>>,
    tree_key: String,
}

fn sha(bytes: &[u8]) -> String {
    fullfold_core::sync::protocol::sha256_hex(bytes)
}

fn build_fixture() -> Fixture {
    let mut routes = HashMap::new();
    let mut put = |rel: &str, bytes: &[u8]| {
        routes.insert(format!("sync/{rel}"), bytes.to_vec());
    };
    put(&format!("o/{}", sha(library_json())), library_json());
    put(&format!("o/{}", sha(item_0201_json())), item_0201_json());
    put(&format!("o/{}", sha(item_0202_json())), item_0202_json());
    put(&format!("o/{}", sha(original_0201_png())), original_0201_png());
    put(&format!("o/{}", sha(original_0202_jpg())), original_0202_jpg());
    let entries = vec![
        TreeEntry {
            path: "meta/library.json".into(),
            sha: sha(library_json()),
            size: library_json().len() as u64,
            chunked: false,
        },
        TreeEntry {
            path: format!("{ITEM_0201}/files/original.png"),
            sha: sha(original_0201_png()),
            size: original_0201_png().len() as u64,
            chunked: false,
        },
        TreeEntry {
            path: format!("{ITEM_0201}/item.json"),
            sha: sha(item_0201_json()),
            size: item_0201_json().len() as u64,
            chunked: false,
        },
        TreeEntry {
            path: format!("{ITEM_0202}/files/original.jpg"),
            sha: sha(original_0202_jpg()),
            size: original_0202_jpg().len() as u64,
            chunked: false,
        },
        TreeEntry {
            path: format!("{ITEM_0202}/item.json"),
            sha: sha(item_0202_json()),
            size: item_0202_json().len() as u64,
            chunked: false,
        },
    ];
    let tree = Tree::new(entries).expect("合法树");
    let tree_bytes = tree.canonical_bytes();
    let tree_key = tree.sha();
    routes.insert(format!("sync/t/{tree_key}"), tree_bytes);
    let commit = Commit::new(
        1,
        tree_key.clone(),
        vec![],
        "alice-device",
        "Alice 的 AVD",
        1_796_000_000_000,
        "spike fixture",
    );
    let commit_key = commit.sha();
    routes.insert(format!("sync/m/{commit_key}"), commit.canonical_bytes());
    let head = Head::new(
        1,
        commit_key.clone(),
        "01hzheadidspike",
        1_796_000_000_500,
        "alice-device",
    );
    routes.insert("sync/head.json".to_string(), head.to_json_bytes());
    Fixture { routes, tree_key }
}

impl Fixture {
    fn key(&self, rel: &str) -> String {
        format!("sync/{rel}")
    }
}

struct TestServer {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl TestServer {
    fn start(routes: HashMap<String, Vec<u8>>, delay: Duration, tamper: Option<(String, Vec<u8>)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
        listener.set_nonblocking(true).expect("非阻塞监听");
        let port = listener.local_addr().expect("本地地址").port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let routes = Arc::new(routes);
        let tamper = tamper.map(|(key, bytes)| (key, Arc::new(bytes)));
        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let routes = Arc::clone(&routes);
                        let tamper = tamper.clone();
                        thread::spawn(move || handle_conn(stream, &routes, delay, tamper.as_ref()));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            port,
            stop,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_conn(
    mut stream: TcpStream,
    routes: &HashMap<String, Vec<u8>>,
    delay: Duration,
    tamper: Option<&(String, Arc<Vec<u8>>)>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1000)));
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(clone) => clone,
        Err(_) => return,
    });
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() {
        return;
    }
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/")
        .trim_start_matches('/')
        .to_string();
    if !delay.is_zero() {
        thread::sleep(delay);
    }
    let body = match tamper {
        Some((key, bytes)) if *key == path => Some(bytes.as_ref().as_slice()),
        _ => routes.get(&path).map(Vec::as_slice),
    };
    match body {
        Some(bytes) => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(bytes);
        }
        None => {
            let head = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
        }
    }
    let _ = stream.flush();
}

fn config(server: &TestServer, timeout_ms: u32) -> ReadConfig {
    ReadConfig {
        base_url: server.base_url(),
        prefix: "sync".to_string(),
        timeout_ms,
    }
}

#[test]
fn catalog_and_media_verified() {
    let fixture = build_fixture();
    let server = TestServer::start(fixture.routes.clone(), Duration::ZERO, None);
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    let page = session.fetch_catalog(0, 8).expect("读取目录");
    assert_eq!(page.head.seq, 1);
    assert_eq!(page.commit_sha, page.head.commit_sha);
    assert_eq!(page.tree_sha, fixture.tree_key);
    assert_eq!(page.entries_total, 5);
    assert_eq!(page.items_total, 2);
    assert_eq!(page.page_size, 8);
    assert_eq!(page.items.len(), 2);
    assert!(page.items.iter().all(|item| item.verified));
    assert!(page.items[0].title.contains("晨雾渐变"));
    assert!(page.items[1].title.contains("Morning Mist Gradient"));
    // 请求数：head + commit + tree + 2×item.json = 5，串行且无多余请求。
    assert_eq!(page.requests, 5);

    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("media");
    let media = session
        .fetch_media("cap_01j9samp1e0000000000000201".to_string(), dest.to_string_lossy().into_owned())
        .expect("读取媒体");
    assert!(media.verified);
    assert_eq!(media.mime, "image/png");
    assert_eq!(media.sha256, sha(original_0201_png()));
    assert_eq!(media.bytes, original_0201_png().len() as u64);
    let written = fs::read(&media.path).expect("落盘文件可读");
    assert_eq!(written, original_0201_png());
    // 1 次 item.json + 1 次 blob。
    assert_eq!(media.requests, 7);
    assert!(dest.join("cap_01j9samp1e0000000000000201.png").exists());

    let second = session
        .fetch_media("cap_01j9samp1e0000000000000202".to_string(), dest.to_string_lossy().into_owned())
        .expect("读取第二张媒体");
    assert_eq!(second.mime, "image/jpeg");
    assert_eq!(fs::read(&second.path).expect("可读"), original_0202_jpg());
    // 复用已绑定提交，不重复拉 head/commit/tree。
    assert_eq!(second.requests, 9);
}

#[test]
fn tampered_media_is_rejected_without_file() {
    let fixture = build_fixture();
    let media_key = fixture.key(&format!("o/{}", sha(original_0201_png())));
    let mut bad = original_0201_png().to_vec();
    bad[0] ^= 0xff;
    let server = TestServer::start(fixture.routes.clone(), Duration::ZERO, Some((media_key, bad)));
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    session.fetch_catalog(0, 8).expect("目录正常");
    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("media");
    let error = session
        .fetch_media("cap_01j9samp1e0000000000000201".to_string(), dest.to_string_lossy().into_owned())
        .expect_err("篡改对象必须拒绝");
    assert!(matches!(error, FfiError::Protocol { .. }), "实际错误：{error:?}");
    assert!(!dest.join("cap_01j9samp1e0000000000000201.png").exists());
    if dest.exists() {
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 0, "不得留下临时文件");
    }
}

#[test]
fn tampered_tree_is_rejected() {
    let fixture = build_fixture();
    let tree_path = fixture.key(&format!("t/{}", fixture.tree_key));
    let bad_tree = b"{\"v\":1,\"entries\":[]}".to_vec();
    let server = TestServer::start(fixture.routes.clone(), Duration::ZERO, Some((tree_path, bad_tree)));
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    let error = session.fetch_catalog(0, 8).expect_err("篡改树必须拒绝");
    match error {
        FfiError::Protocol { detail } => assert!(detail.contains("哈希不一致"), "{detail}"),
        other => panic!("期望协议错误，实际 {other:?}"),
    }
}

#[test]
fn timeout_maps_to_timed_out() {
    let fixture = build_fixture();
    let server = TestServer::start(fixture.routes.clone(), Duration::from_millis(700), None);
    let session = ReadSession::new(config(&server, 150)).expect("创建会话");
    let started = Instant::now();
    let error = session.fetch_catalog(0, 8).expect_err("必须超时");
    assert!(matches!(error, FfiError::TimedOut), "实际错误：{error:?}");
    assert!(started.elapsed() < Duration::from_millis(600), "超时应及时收敛");
}

#[test]
fn body_read_timeout_maps_to_timed_out() {
    // 服务端只发部分响应体后停住：读体阶段超时必须映射为 TimedOut 而非 Network。
    let listener = TcpListener::bind("127.0.0.1:0").expect("绑定本地端口");
    let port = listener.local_addr().expect("本地地址").port();
    let server = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut request = [0u8; 512];
            let _ = std::io::Read::read(&mut stream, &mut request);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 4096\r\nConnection: close\r\n\r\npartial",
            );
            let _ = stream.flush();
            thread::sleep(Duration::from_millis(700));
        }
    });
    let session = ReadSession::new(ReadConfig {
        base_url: format!("http://127.0.0.1:{port}"),
        prefix: "sync".to_string(),
        timeout_ms: 200,
    })
    .expect("创建会话");
    let started = Instant::now();
    let error = session.fetch_catalog(0, 8).expect_err("读体阶段必须超时");
    assert!(matches!(error, FfiError::TimedOut), "实际错误：{error:?}");
    assert!(started.elapsed() < Duration::from_millis(700), "超时应及时收敛");
    server.join().expect("服务线程");
}

#[test]
fn cancel_during_inflight_request_discards_result() {
    let fixture = build_fixture();
    let server = TestServer::start(fixture.routes.clone(), Duration::from_millis(600), None);
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    let worker = Arc::clone(&session);
    let started = Instant::now();
    let handle = thread::spawn(move || worker.fetch_catalog(0, 8));
    thread::sleep(Duration::from_millis(120));
    session.cancel();
    let error = handle.join().expect("线程不 panic").expect_err("必须取消");
    assert!(matches!(error, FfiError::Cancelled), "实际错误：{error:?}");
    assert!(started.elapsed() < Duration::from_millis(1200), "取消后不再继续后续请求");
    // 取消后的会话不得再发起或提交任何读取。
    assert!(matches!(session.fetch_catalog(0, 8), Err(FfiError::Cancelled)));
    let dir = tempfile::tempdir().expect("临时目录");
    let dest = dir.path().join("media");
    assert!(matches!(
        session.fetch_media("cap_01j9samp1e0000000000000201".to_string(), dest.to_string_lossy().into_owned()),
        Err(FfiError::Cancelled)
    ));
    assert!(!dest.exists(), "取消后不得创建或提交产物");
}

#[test]
fn page_size_is_bounded_and_paged() {
    let fixture = build_fixture();
    let server = TestServer::start(fixture.routes.clone(), Duration::ZERO, None);
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    let big = session.fetch_catalog(0, 100).expect("页大小应被钳制");
    assert_eq!(big.page_size, MAX_PAGE_SIZE);
    assert_eq!(big.items.len(), 2);
    let tail = session.fetch_catalog(1, 8).expect("第二页");
    assert_eq!(tail.items.len(), 1);
    assert!(tail.items[0].title.contains("Morning Mist"));
    let beyond = session.fetch_catalog(9, 8).expect("越界页为空");
    assert!(beyond.items.is_empty());
    assert!(matches!(
        session.fetch_catalog(0, 0),
        Err(FfiError::InvalidConfig { .. })
    ));
}

#[test]
fn invalid_config_is_rejected() {
    let valid = |base_url: &str, prefix: &str, timeout_ms: u32| ReadConfig {
        base_url: base_url.to_string(),
        prefix: prefix.to_string(),
        timeout_ms,
    };
    assert!(matches!(
        ReadSession::new(valid("ftp://example.com", "sync", 1000)),
        Err(FfiError::InvalidConfig { .. })
    ));
    assert!(matches!(
        ReadSession::new(valid("http://127.0.0.1:1", "../etc", 1000)),
        Err(FfiError::InvalidConfig { .. })
    ));
    assert!(matches!(
        ReadSession::new(valid("http://127.0.0.1:1", "sync", 0)),
        Err(FfiError::InvalidConfig { .. })
    ));
    let session = ReadSession::new(valid("http://127.0.0.1:1/", "/sync/", 1000)).expect("归一化前缀");
    assert_eq!(session.config.prefix, "sync");
    assert_eq!(session.config.base_url, "http://127.0.0.1:1");
    assert!(matches!(
        session.fetch_media("../evil".to_string(), "x".to_string()),
        Err(FfiError::InvalidConfig { .. })
    ));
}

#[test]
fn missing_object_is_not_found() {
    let mut fixture = build_fixture();
    let commit_key = fixture
        .routes
        .keys()
        .find(|key| key.starts_with("sync/m/"))
        .cloned()
        .expect("commit 键");
    fixture.routes.remove(&commit_key);
    let server = TestServer::start(fixture.routes.clone(), Duration::ZERO, None);
    let session = ReadSession::new(config(&server, 3000)).expect("创建会话");
    let error = session.fetch_catalog(0, 8).expect_err("缺对象必须报错");
    assert!(matches!(error, FfiError::NotFound { .. }), "实际错误：{error:?}");
}
