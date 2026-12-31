//! WebDAV 真实本地 Apache 集成与定向协议模拟回归。
//!
//! 真实路径只使用系统 `/usr/sbin/httpd` + mod_dav/mod_dav_fs 的临时独立配置、
//! 回环 127.0.0.1 随机端口、临时 htpasswd 与合成数据；不修改系统配置、不联网。
//! 限流、重定向、强 ETag 条件写、截断 XML 等异常另用本地回环 HTTP 模拟服务验证。

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use fullfold_core::sync::{
    BoundedObject, BoundedRead, CatalogReader, ConditionalPut, SyncStorage, WebDavStorage,
};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Fullfold,
    ImportSource, Patch,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use sha2::{Digest, Sha256};

const TEST_USER: &str = "fullfold_test_user";
const TEST_PASS: &str = "fullfold_test_pass_123";
const RAW_LOCK_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?><D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype><D:owner><D:href>fullfold-test-peer</D:href></D:owner></D:lockinfo>"#;

fn png_bytes(seed: u8, size: u32) -> Vec<u8> {
    let mut image = RgbaImage::new(size, size);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([
            seed.wrapping_add(x as u8 * 5),
            seed.wrapping_add(y as u8 * 7),
            150,
            255,
        ]);
    }
    let mut buffer = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut buffer, ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 63) as usize] as char);
        out.push(TABLE[((triple >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn data_url(bytes: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64_encode(bytes))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn article_payload(markdown: &str, seed: u8, title: &str) -> CapturePayload {
    let inline_png = png_bytes(seed, 12);
    let cover_png = png_bytes(seed.wrapping_add(1), 12);
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head><body><article><p>{markdown}</p></article></body></html>"
    );
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.test/webdav-article".to_string(),
            title: title.to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        images: vec![
            CaptureImage {
                url: "https://example.test/inline.png".to_string(),
                alt: "正文配图".to_string(),
                role: "inline".to_string(),
                data_base64: Some(data_url(&inline_png)),
                ..Default::default()
            },
            CaptureImage {
                url: "https://example.test/cover.png".to_string(),
                alt: "封面".to_string(),
                role: "cover".to_string(),
                data_base64: Some(data_url(&cover_png)),
                ..Default::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown: markdown.to_string(),
            html,
            text: markdown.to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            ..Default::default()
        }),
        tags: vec!["webdav".to_string()],
        note: "webdav note".to_string(),
        ..Default::default()
    }
}

fn import_png(library: &Fullfold, name: &str, bytes: Vec<u8>) -> String {
    library
        .import(
            vec![ImportSource::Bytes {
                bytes,
                filename: name.to_string(),
            }],
            &mut |_| {},
        )
        .unwrap()
        .imported_ids[0]
        .clone()
}

struct ApacheServer {
    temp: tempfile::TempDir,
    port: u16,
    config_path: PathBuf,
    running: bool,
}

impl ApacheServer {
    fn start() -> Result<Self, String> {
        if !Path::new("/usr/sbin/httpd").is_file() || !Path::new("/usr/sbin/htpasswd").is_file() {
            return Err(
                "缺少本机独立 Apache WebDAV 组件：需要 /usr/sbin/httpd 与 /usr/sbin/htpasswd"
                    .to_string(),
            );
        }
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|error| format!("无法绑定隔离 Apache 回环端口：{error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| format!("无法读取隔离 Apache 端口：{error}"))?
            .port();
        drop(listener);
        let temp = tempfile::tempdir().map_err(|error| format!("无法创建隔离临时目录：{error}"))?;
        for dir in ["dav", "logs", "run"] {
            fs::create_dir_all(temp.path().join(dir))
                .map_err(|error| format!("无法创建隔离目录 {dir}：{error}"))?;
        }
        let htpasswd = temp.path().join("htpasswd");
        let status = Command::new("/usr/sbin/htpasswd")
            .args(["-bc"])
            .arg(&htpasswd)
            .args([TEST_USER, TEST_PASS])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| format!("无法启动隔离 htpasswd：{error}"))?;
        if !status.success() {
            return Err(format!("隔离 htpasswd 初始化失败：{status}"));
        }
        let dav_root = temp.path().join("dav");
        let config_path = temp.path().join("httpd.conf");
        let config = format!(
            r#"ServerRoot "/usr"
ServerName 127.0.0.1
PidFile "{}"
Listen 127.0.0.1:{port}
LoadModule mpm_prefork_module libexec/apache2/mod_mpm_prefork.so
LoadModule authn_core_module libexec/apache2/mod_authn_core.so
LoadModule authz_core_module libexec/apache2/mod_authz_core.so
LoadModule authz_user_module libexec/apache2/mod_authz_user.so
LoadModule authn_file_module libexec/apache2/mod_authn_file.so
LoadModule auth_basic_module libexec/apache2/mod_auth_basic.so
LoadModule dav_module libexec/apache2/mod_dav.so
LoadModule dav_fs_module libexec/apache2/mod_dav_fs.so
LoadModule dav_lock_module libexec/apache2/mod_dav_lock.so
LoadModule mime_module libexec/apache2/mod_mime.so
LoadModule log_config_module libexec/apache2/mod_log_config.so
LoadModule unixd_module libexec/apache2/mod_unixd.so
ErrorLog "{}"
CustomLog "{}" common
DocumentRoot "{}"
DavLockDB "{}"
<Directory "{}">
    Dav On
    Options None
    AuthType Basic
    AuthName "Fullfold Isolated WebDAV Test"
    AuthUserFile "{}"
    Require valid-user
</Directory>
"#,
            temp.path().join("run/httpd.pid").display(),
            temp.path().join("logs/error.log").display(),
            temp.path().join("logs/access.log").display(),
            dav_root.display(),
            temp.path().join("run/DavLock").display(),
            dav_root.display(),
            htpasswd.display(),
        );
        fs::write(&config_path, config)
            .map_err(|error| format!("无法写入隔离 Apache 配置：{error}"))?;
        let mut server = Self {
            temp,
            port,
            config_path,
            running: false,
        };
        server
            .spawn_daemon()
            .map_err(|error| format!("隔离 Apache 启动失败：{error}"))?;
        Ok(server)
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    fn dav_root(&self) -> PathBuf {
        self.temp.path().join("dav")
    }

    fn is_listening(&self) -> bool {
        TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], self.port)),
            Duration::from_millis(100),
        )
        .is_ok()
    }

    fn spawn_daemon(&mut self) -> std::io::Result<()> {
        let output = Command::new("/usr/sbin/httpd")
            .arg("-f")
            .arg(&self.config_path)
            .output()?;
        if !output.status.success() {
            let log =
                fs::read_to_string(self.temp.path().join("logs/error.log")).unwrap_or_default();
            return Err(std::io::Error::other(format!(
                "隔离 httpd 启动失败：{}；stderr={}；日志：{log}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        self.running = true;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if TcpStream::connect_timeout(
                &SocketAddr::from(([127, 0, 0, 1], self.port)),
                Duration::from_millis(100),
            )
            .is_ok()
            {
                return Ok(());
            }
            if Instant::now() > deadline {
                return Err(std::io::Error::other("隔离 httpd 启动超时"));
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn stop(&mut self) {
        if !self.running {
            return;
        }
        let _ = Command::new("/usr/sbin/httpd")
            .arg("-f")
            .arg(&self.config_path)
            .arg("-k")
            .arg("stop")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if TcpStream::connect_timeout(
                &SocketAddr::from(([127, 0, 0, 1], self.port)),
                Duration::from_millis(50),
            )
            .is_err()
            {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        // 给主进程收尾日志与清理 pid 文件留出极短时间。
        thread::sleep(Duration::from_millis(100));
        self.running = false;
    }

    fn restart(&mut self) {
        self.stop();
        self.spawn_daemon().expect("隔离 httpd 重启失败");
    }
}

impl Drop for ApacheServer {
    fn drop(&mut self) {
        self.stop();
    }
}

struct RawDavResponse {
    status: u16,
    headers: BTreeMap<String, String>,
}

fn raw_dav_request(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> RawDavResponse {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("连接隔离 Apache 失败");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let auth = base64_encode(format!("{TEST_USER}:{TEST_PASS}").as_bytes());
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Basic {auth}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
    stream.flush().unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("Apache 原始响应缺少头部结束标记");
    let text = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = text.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .expect("Apache 原始响应状态行非法");
    let mut parsed = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            parsed.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    RawDavResponse {
        status,
        headers: parsed,
    }
}

struct CountingDav<'a> {
    inner: &'a WebDavStorage,
    gets: RefCell<Vec<(String, usize)>>,
    puts: RefCell<Vec<String>>,
    conditional_puts: RefCell<Vec<String>>,
    lists: RefCell<Vec<String>>,
}

impl<'a> CountingDav<'a> {
    fn new(inner: &'a WebDavStorage) -> Self {
        Self {
            inner,
            gets: RefCell::new(Vec::new()),
            puts: RefCell::new(Vec::new()),
            conditional_puts: RefCell::new(Vec::new()),
            lists: RefCell::new(Vec::new()),
        }
    }
}

impl SyncStorage for CountingDav<'_> {
    fn get(&self, key: &str) -> fullfold_core::Result<Option<Vec<u8>>> {
        let value = self.inner.get(key)?;
        self.gets
            .borrow_mut()
            .push((key.to_string(), value.as_ref().map(Vec::len).unwrap_or(0)));
        Ok(value)
    }
    fn get_bounded(&self, key: &str, max_bytes: u64) -> fullfold_core::Result<BoundedObject> {
        let value = self.inner.get_bounded(key, max_bytes)?;
        let read = match &value {
            BoundedObject::Found(bytes) => bytes.len(),
            BoundedObject::TooLarge { bytes_read }
            | BoundedObject::Deferred { bytes_read } => *bytes_read as usize,
            BoundedObject::Missing => 0,
        };
        self.gets.borrow_mut().push((key.to_string(), read));
        Ok(value)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> fullfold_core::Result<()> {
        self.puts.borrow_mut().push(key.to_string());
        self.inner.put(key, bytes)
    }
    fn list(&self, prefix: &str) -> fullfold_core::Result<Vec<String>> {
        self.lists.borrow_mut().push(prefix.to_string());
        self.inner.list(prefix)
    }
    fn get_with_version(
        &self,
        key: &str,
    ) -> fullfold_core::Result<Option<fullfold_core::sync::VersionedBytes>> {
        let value = self.inner.get_with_version(key)?;
        self.gets.borrow_mut().push((
            key.to_string(),
            value.as_ref().map(|v| v.bytes.len()).unwrap_or(0),
        ));
        Ok(value)
    }
    fn put_if_version(
        &self,
        key: &str,
        bytes: &[u8],
        expected_version: Option<&str>,
    ) -> fullfold_core::Result<ConditionalPut> {
        self.conditional_puts.borrow_mut().push(key.to_string());
        self.inner.put_if_version(key, bytes, expected_version)
    }
}

#[test]
#[ignore = "需要本机独立 Apache WebDAV 环境"]
fn webdav_real_apache_two_libraries_roundtrip_reconnect_and_readonly_recent() {
    let mut server = ApacheServer::start().expect("需要本机独立 Apache WebDAV 环境");
    let dav_root = server.dav_root();
    let storage = WebDavStorage::new(&server.base_url(), TEST_USER, TEST_PASS).unwrap();
    assert!(!format!("{storage:?}").contains(TEST_PASS));
    assert!(!format!("{storage:?}").contains(TEST_USER));

    // 只读连接测试与缺失对象/目录不得创建任何远端文件或目录。
    storage.test_connection().unwrap();
    assert_eq!(fs::read_dir(&dav_root).unwrap().count(), 0);
    let wrong = WebDavStorage::new(&server.base_url(), TEST_USER, "wrong-pass-xyz").unwrap();
    let auth_err = wrong.test_connection().unwrap_err().to_string();
    assert!(
        auth_err.contains("401") || auth_err.contains("认证"),
        "{auth_err}"
    );
    assert!(!auth_err.contains("wrong-pass-xyz"));
    assert_eq!(fs::read_dir(&dav_root).unwrap().count(), 0);
    assert!(storage.get("library.json").unwrap().is_none());
    assert!(storage.list("devices/").unwrap().is_empty());
    assert_eq!(fs::read_dir(&dav_root).unwrap().count(), 0);

    let libs = tempfile::tempdir().unwrap();
    let lib_a = libs.path().join("lib_a");
    let lib_b = libs.path().join("lib_b");
    let a = Fullfold::open_with_sync_install_id(&lib_a, "install-webdav-a").unwrap();
    a.sync_enable().unwrap();

    // 首次上传：35 条图片形成多页目录，覆盖 MKCOL 父目录与附件/批次日志。
    let mut image_ids = Vec::new();
    for index in 0..35u8 {
        image_ids.push(import_png(
            &a,
            &format!("wd-{index}.png"),
            png_bytes(index, 8),
        ));
    }
    let first_push = a.sync_push(&storage).unwrap();
    assert_eq!(first_push.changes, 35);
    assert!(remote_file(&dav_root, "library.json").is_file());
    let library_id = a.info().id.clone();

    // 第二台隔离空库加入同一远端并拉取。
    let b = Fullfold::open_with_sync_install_id(&lib_b, "install-webdav-b").unwrap();
    let joined = b.sync_join(&storage).unwrap();
    assert_eq!(joined.library_id.as_deref(), Some(library_id.as_str()));
    let pulled_b = b.sync_pull(&storage).unwrap();
    assert_eq!(pulled_b.items_created, 35);
    assert_eq!(b.item(&image_ids[0]).unwrap().title, "wd-0");

    // 带图剪藏双向往返：A 抓文章（正文+内嵌图+封面），B 拉取后可读正文与附件。
    let article_id = a
        .save_capture(
            &article_payload(
                "# WebDAV 文章\n\n真实 Apache 带图剪藏正文。",
                77,
                "带图剪藏",
            ),
            &mut |_| {},
        )
        .unwrap()
        .items[0]
        .clone();
    a.sync_push(&storage).unwrap();
    b.sync_pull(&storage).unwrap();
    let article_b = b.item(&article_id).unwrap();
    assert_eq!(article_b.title, "带图剪藏");
    let doc_b = b.article(&article_id).unwrap();
    let body_b = fs::read_to_string(&doc_b.markdown_path).unwrap();
    assert!(body_b.contains("真实 Apache 带图剪藏正文"), "{body_b}");
    assert!(!article_b.inline_images.is_empty());
    let dir_b = item_dir_of(&b, &article_id);
    for image in &article_b.inline_images {
        assert!(
            dir_b.join(&image.path).is_file(),
            "B 缺少正文配图 {}",
            image.path
        );
    }

    // 反向改名：B 改名推回，A 拉取看到。
    b.patch(
        &article_id,
        &Patch {
            title: Some("乙端反向改名".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    b.sync_push(&storage).unwrap();
    a.sync_pull(&storage).unwrap();
    assert_eq!(a.item(&article_id).unwrap().title, "乙端反向改名");

    // 断线重连：停掉自己的隔离 httpd，推送失败保留待发；重启后同库重试成功。
    a.patch(
        &article_id,
        &Patch {
            title: Some("断线重连后标题".to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    server.stop();
    let offline_err = a.sync_push(&storage).unwrap_err().to_string();
    assert!(offline_err.contains("WebDAV"), "{offline_err}");
    assert!(a.sync_status().unwrap().pending_changes >= 1);
    server.restart();
    a.sync_push(&storage).unwrap();
    b.sync_pull(&storage).unwrap();
    assert_eq!(b.item(&article_id).unwrap().title, "断线重连后标题");

    // 过期版本拒绝 + If-None-Match 创建互斥（Apache 弱 ETag 走写锁校验路径）。
    let probe_key = "probe/version.json";
    let created = storage.put_if_version(probe_key, b"v1", None).unwrap();
    assert!(matches!(created, ConditionalPut::Written { .. }));
    assert_eq!(
        storage.put_if_version(probe_key, b"bad", None).unwrap(),
        ConditionalPut::Conflict
    );
    assert_eq!(storage.get(probe_key).unwrap().as_deref(), Some(&b"v1"[..]));
    let old_version = storage
        .get_with_version(probe_key)
        .unwrap()
        .unwrap()
        .version;
    assert!(matches!(
        storage
            .put_if_version(probe_key, b"v2", Some(&old_version))
            .unwrap(),
        ConditionalPut::Written { .. }
    ));
    assert_eq!(
        storage
            .put_if_version(probe_key, b"stale", Some(&old_version))
            .unwrap(),
        ConditionalPut::Conflict
    );
    assert_eq!(storage.get(probe_key).unwrap().as_deref(), Some(&b"v2"[..]));

    // 对端真实写锁冲突：不得误报成功或覆盖，释放后同版本可重试。
    let peer_lock = raw_dav_request(
        server.port,
        "LOCK",
        "/probe/version.json",
        &[
            ("Depth", "0"),
            ("Timeout", "Second-30"),
            ("Content-Type", "application/xml; charset=utf-8"),
        ],
        RAW_LOCK_BODY.as_bytes(),
    );
    assert!(
        matches!(peer_lock.status, 200 | 201),
        "对端 LOCK 失败：{} {:?}",
        peer_lock.status,
        peer_lock.headers
    );
    let peer_token = peer_lock
        .headers
        .get("lock-token")
        .cloned()
        .expect("对端 LOCK 响应缺少 Lock-Token");
    let locked_version = storage
        .get_with_version(probe_key)
        .unwrap()
        .unwrap()
        .version;
    assert_eq!(
        storage
            .put_if_version(probe_key, b"v3", Some(&locked_version))
            .unwrap(),
        ConditionalPut::Conflict
    );
    assert_eq!(storage.get(probe_key).unwrap().as_deref(), Some(&b"v2"[..]));
    let unlock = raw_dav_request(
        server.port,
        "UNLOCK",
        "/probe/version.json",
        &[("Lock-Token", peer_token.as_str())],
        b"",
    );
    assert!(
        matches!(unlock.status, 200 | 204),
        "对端 UNLOCK 失败：{} {:?}",
        unlock.status,
        unlock.headers
    );
    assert!(matches!(
        storage
            .put_if_version(probe_key, b"v3", Some(&locked_version))
            .unwrap(),
        ConditionalPut::Written { .. }
    ));
    assert_eq!(storage.get(probe_key).unwrap().as_deref(), Some(&b"v3"[..]));

    // 另一台不同库 ID 的设备不能错库覆盖 library.json 库头。
    let lib_other = libs.path().join("lib_other");
    let other = Fullfold::open_with_sync_install_id(&lib_other, "install-webdav-other").unwrap();
    other.sync_enable().unwrap();
    import_png(&other, "other.png", png_bytes(200, 8));
    assert!(other.sync_push(&storage).is_err());
    let header: serde_json::Value =
        serde_json::from_slice(&fs::read(remote_file(&dav_root, "library.json")).unwrap()).unwrap();
    assert_eq!(header["library_id"], library_id);

    // 只读首屏：只读目录页/预览，零写、零列举；按需正文/媒体再读附件。
    let cache = libs.path().join("reader-cache");
    let reader_storage = CountingDav::new(&storage);
    let reader = CatalogReader::new(&reader_storage, &library_id, &cache);
    let recent = reader.open_recent().unwrap();
    assert_eq!(recent.items.len(), 30);
    assert!(recent.next_cursor.is_some());
    assert!(reader_storage.puts.borrow().is_empty());
    assert!(reader_storage.conditional_puts.borrow().is_empty());
    assert!(reader_storage.lists.borrow().is_empty());
    let manifest_value: serde_json::Value =
        serde_json::from_slice(&fs::read(remote_file(&dav_root, "catalog/manifest.json")).unwrap())
            .unwrap();
    let mut remaining = 30usize;
    let mut needed_pages = 0usize;
    for page in manifest_value["pages"].as_array().unwrap() {
        if remaining == 0 {
            break;
        }
        remaining = remaining.saturating_sub(page["live_count"].as_u64().unwrap() as usize);
        needed_pages += 1;
    }
    assert!(needed_pages >= 1 && needed_pages <= 2);
    let gets = reader_storage.gets.borrow();
    assert_eq!(
        gets.len(),
        1 + needed_pages + 30,
        "首屏应只读 1 清单 + {needed_pages} 个所需目录页 + 30 条预览：{:?}",
        gets.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>()
    );
    assert_eq!(
        gets.iter()
            .filter(|(key, _)| key == "catalog/manifest.json")
            .count(),
        1
    );
    assert_eq!(
        gets.iter()
            .filter(|(key, _)| key.starts_with("catalog/pages/"))
            .count(),
        needed_pages
    );
    assert_eq!(
        gets.iter()
            .filter(|(key, _)| key.starts_with("catalog/previews/"))
            .count(),
        30
    );
    assert!(
        gets.iter()
            .all(|(key, bytes)| { key.starts_with("catalog/") && *bytes > 0 })
    );
    drop(gets);
    let article_entry = recent
        .items
        .iter()
        .find(|item| item.entry.id == article_id)
        .expect("文章应在最近 30 条首屏内");
    let body = reader.read_body(&article_entry.entry).unwrap();
    assert!(
        String::from_utf8(body)
            .unwrap()
            .contains("真实 Apache 带图剪藏正文")
    );
    let media = reader.read_media(&article_entry.entry.media[0]).unwrap();
    assert_eq!(media.len() as u64, article_entry.entry.media[0].bytes);
    assert_eq!(sha256_hex(&media), article_entry.entry.media[0].sha256);
    assert!(reader_storage.puts.borrow().is_empty());
    assert!(reader_storage.conditional_puts.borrow().is_empty());
    assert!(reader_storage.lists.borrow().is_empty());
    server.stop();
    assert!(!server.is_listening(), "隔离 Apache 停止后仍在监听端口");
}

fn item_dir_of(library: &Fullfold, id: &str) -> PathBuf {
    let mut dir = library
        .original_path(&id.to_string())
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    while !dir.join("item.json").is_file() {
        dir = dir.parent().unwrap().to_path_buf();
    }
    dir
}

fn remote_file(root: &Path, key: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in key.split('/') {
        path.push(part);
    }
    path
}

// ---------------------------------------------------------------------------
// 定向本机 HTTP 模拟：强 ETag 条件写、重定向、限流重试、XML 截断与弱 ETag 拒写。
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct MockRequest {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

#[derive(Debug, Clone)]
struct MockResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    send_bytes: Option<usize>,
    chunked: bool,
}

impl MockResponse {
    fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
            send_bytes: None,
            chunked: false,
        }
    }
    fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }
    fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
    fn truncated(mut self, bytes: usize) -> Self {
        self.send_bytes = Some(bytes);
        self
    }
    fn chunked(mut self) -> Self {
        self.chunked = true;
        self
    }
}

struct MockServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    requests: Arc<Mutex<Vec<MockRequest>>>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&MockRequest) -> MockResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop_thread = stop.clone();
        let requests_thread = requests.clone();
        let handler = Arc::new(handler);
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        if let Some(request) = read_mock_request(&mut stream) {
                            requests_thread.lock().unwrap().push(request.clone());
                            let response = handler(&request);
                            let _ = write_mock_response(&mut stream, &response);
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            stop,
            requests,
            handle: Some(handle),
        }
    }

    fn base_url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    fn requests(&self) -> Vec<MockRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_mock_request(stream: &mut TcpStream) -> Option<MockRequest> {
    let mut buffer = Vec::new();
    let mut temp = [0u8; 4096];
    let header_end = loop {
        if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break position;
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
    let header_text = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = buffer[header_end + 4..].to_vec();
    while body.len() < content_length {
        let read = stream.read(&mut temp).ok()?;
        if read == 0 {
            return None;
        }
        body.extend_from_slice(&temp[..read]);
    }
    body.truncate(content_length);
    Some(MockRequest {
        method,
        path,
        headers,
        body,
    })
}

fn write_mock_response(stream: &mut TcpStream, response: &MockResponse) -> std::io::Result<()> {
    let mut out = format!("HTTP/1.1 {} Mock\r\nConnection: close\r\n", response.status);
    if response.chunked {
        out.push_str("Transfer-Encoding: chunked\r\n");
    } else {
        out.push_str(&format!("Content-Length: {}\r\n", response.body.len()));
    }
    for (name, value) in &response.headers {
        out.push_str(&format!("{name}: {value}\r\n"));
    }
    out.push_str("\r\n");
    stream.write_all(out.as_bytes())?;
    if response.chunked {
        let split = response.body.len() / 2;
        for chunk in [&response.body[..split], &response.body[split..]] {
            if chunk.is_empty() {
                continue;
            }
            stream.write_all(format!("{:x}\r\n", chunk.len()).as_bytes())?;
            stream.write_all(chunk)?;
            stream.write_all(b"\r\n")?;
        }
        stream.write_all(b"0\r\n\r\n")?;
    } else {
        let send = response
            .send_bytes
            .map(|bytes| bytes.min(response.body.len()))
            .unwrap_or(response.body.len());
        stream.write_all(&response.body[..send])?;
    }
    stream.flush()
}

#[test]
fn webdav_rejects_insecure_urls_bad_keys_and_never_leaks_credentials() {
    assert!(WebDavStorage::new("http://example.test/dav", "u", "p").is_err());
    assert!(WebDavStorage::new("https://example.test/dav", "u", "p").is_ok());
    assert!(WebDavStorage::new("http://127.0.0.1:9/dav", "u", "p").is_ok());
    assert!(WebDavStorage::new("http://localhost:9/dav", "u", "p").is_ok());
    assert!(WebDavStorage::new("http://[::1]:9/dav", "u", "p").is_ok());
    assert!(WebDavStorage::new("https://user:pass@example.test/dav", "u", "p").is_err());
    assert!(WebDavStorage::new("https://example.test/dav?x=1", "u", "p").is_err());
    assert!(WebDavStorage::new("https://example.test/dav#frag", "u", "p").is_err());
    let storage =
        WebDavStorage::new("http://127.0.0.1:9/dav/", "alice", "secret-pass-xyz").unwrap();
    let debug = format!("{storage:?}");
    assert!(!debug.contains("secret-pass-xyz"));
    assert!(!debug.contains("alice"));
    for key in ["../escape", "a/../../escape", "/absolute", "", "bad key"] {
        let error = storage.get(key).unwrap_err().to_string();
        assert!(
            error.contains("键") || error.contains("非法"),
            "{key}: {error}"
        );
    }
    assert!(storage.list("../").is_err());
    assert!(storage.list("bad//prefix").is_err());
}

#[test]
fn webdav_distinguishes_rejected_credentials_from_missing_permissions() {
    let server = MockServer::start(|request| {
        let status = match request.path.as_str() {
            "/dav/auth" => 401,
            "/dav/denied" => 403,
            _ => 500,
        };
        MockResponse::new(status)
    });
    let storage = WebDavStorage::new(&server.base_url("/dav/"), "u", "p").unwrap();
    assert!(storage.get("auth").unwrap_err().cloud_sync_auth_failed());
    let denied = storage.get("denied").unwrap_err();
    assert!(!denied.cloud_sync_auth_failed());
    assert!(denied.to_string().contains("权限不足"));
}

#[test]
fn webdav_strong_etag_if_match_and_if_none_match_conflicts() {
    let state = Arc::new(Mutex::new(BTreeMap::<String, (String, Vec<u8>)>::new()));
    let state_handler = state.clone();
    let server = MockServer::start(move |request| {
        let mut map = state_handler.lock().unwrap();
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/dav/a.json") => match map.get("a.json") {
                Some((etag, body)) => MockResponse::new(200)
                    .header("ETag", etag)
                    .body(body.clone()),
                None => MockResponse::new(404),
            },
            ("PUT", "/dav/a.json") => {
                if request.headers.get("if-none-match").map(String::as_str) == Some("*") {
                    if map.contains_key("a.json") {
                        return MockResponse::new(412);
                    }
                    map.insert(
                        "a.json".to_string(),
                        ("\"v1\"".to_string(), request.body.clone()),
                    );
                    // 故意不在 201 响应带 ETag，验证客户端通过 GET 归一化版本。
                    return MockResponse::new(201);
                }
                if let Some(expected) = request.headers.get("if-match") {
                    let matches = map.get("a.json").is_some_and(|(etag, _)| etag == expected);
                    if !matches {
                        return MockResponse::new(412);
                    }
                    let etag = if request.body == b"one" {
                        "\"v1\""
                    } else if request.body == b"two" {
                        "\"v2\""
                    } else {
                        "\"v3\""
                    };
                    map.insert(
                        "a.json".to_string(),
                        (etag.to_string(), request.body.clone()),
                    );
                    return MockResponse::new(204).header("ETag", etag);
                }
                MockResponse::new(400)
            }
            _ => MockResponse::new(404),
        }
    });
    let storage = WebDavStorage::new(&server.base_url("/dav/"), "u", "p").unwrap();
    let created = storage.put_if_version("a.json", b"one", None).unwrap();
    assert!(matches!(created, ConditionalPut::Written { .. }));
    assert_eq!(
        storage.put_if_version("a.json", b"bad", None).unwrap(),
        ConditionalPut::Conflict
    );
    assert_eq!(storage.get("a.json").unwrap().unwrap(), b"one");
    let v1 = storage.get_with_version("a.json").unwrap().unwrap();
    assert_eq!(v1.version, "\"v1\"");
    let updated = storage
        .put_if_version("a.json", b"two", Some(&v1.version))
        .unwrap();
    assert!(matches!(updated, ConditionalPut::Written { .. }));
    let stale = storage
        .put_if_version("a.json", b"bad", Some(&v1.version))
        .unwrap();
    assert_eq!(stale, ConditionalPut::Conflict);
    assert_eq!(storage.get("a.json").unwrap().unwrap(), b"two");
    let requests = server.requests();
    assert!(requests.iter().any(|request| {
        request.method == "PUT"
            && request.headers.get("if-none-match").map(String::as_str) == Some("*")
    }));
    assert!(requests.iter().any(|request| {
        request.method == "PUT"
            && request.headers.get("if-match").map(String::as_str) == Some("\"v1\"")
    }));
}

#[test]
fn webdav_non_lock_put_requires_exact_readback_before_success() {
    let state = Arc::new(Mutex::new(BTreeMap::from([
        (
            "async.json".to_string(),
            ("\"v0\"".to_string(), b"old-async".to_vec()),
        ),
        (
            "race.json".to_string(),
            ("\"v1\"".to_string(), b"old-race".to_vec()),
        ),
    ])));
    let state_handler = state.clone();
    let server = MockServer::start(move |request| {
        let mut map = state_handler.lock().unwrap();
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/dav/ok.json")
            | ("GET", "/dav/changed.json")
            | ("GET", "/dav/gone.json")
            | ("GET", "/dav/async.json")
            | ("GET", "/dav/race.json") => {
                let key = request.path.trim_start_matches("/dav/");
                match map.get(key) {
                    Some((etag, body)) => MockResponse::new(200)
                        .header("ETag", etag)
                        .body(body.clone()),
                    None => MockResponse::new(404),
                }
            }
            ("PUT", "/dav/ok.json") => {
                if request.headers.get("if-none-match").map(String::as_str) == Some("*") {
                    map.insert(
                        "ok.json".to_string(),
                        ("W/\"w1\"".to_string(), request.body.clone()),
                    );
                    MockResponse::new(201)
                } else {
                    MockResponse::new(412)
                }
            }
            ("PUT", "/dav/changed.json") => {
                map.insert(
                    "changed.json".to_string(),
                    ("\"v9\"".to_string(), b"other-writer".to_vec()),
                );
                MockResponse::new(201)
            }
            ("PUT", "/dav/gone.json") => MockResponse::new(201),
            ("PUT", "/dav/async.json") => MockResponse::new(202),
            ("PUT", "/dav/race.json") => {
                if request.headers.get("if-match").map(String::as_str) == Some("\"v1\"") {
                    map.insert(
                        "race.json".to_string(),
                        ("\"v2\"".to_string(), b"other-race".to_vec()),
                    );
                    MockResponse::new(204)
                } else {
                    MockResponse::new(412)
                }
            }
            _ => MockResponse::new(404),
        }
    });
    let storage = WebDavStorage::new(&server.base_url("/dav/"), "u", "p").unwrap();

    let ok = storage.put_if_version("ok.json", b"mine-ok", None).unwrap();
    assert_eq!(
        ok,
        ConditionalPut::Written {
            version: format!("lock-sha256:{}", sha256_hex(b"mine-ok")),
        }
    );
    assert_eq!(storage.get("ok.json").unwrap().unwrap(), b"mine-ok");

    assert_eq!(
        storage
            .put_if_version("changed.json", b"mine-changed", None)
            .unwrap(),
        ConditionalPut::Conflict
    );
    assert_eq!(
        storage.get("changed.json").unwrap().unwrap(),
        b"other-writer"
    );

    assert_eq!(
        storage
            .put_if_version("gone.json", b"mine-gone", None)
            .unwrap(),
        ConditionalPut::Conflict
    );
    assert!(storage.get("gone.json").unwrap().is_none());

    let async_error = storage
        .put_if_version("async.json", b"mine-async", Some("\"v0\""))
        .unwrap_err()
        .to_string();
    assert!(
        async_error.contains("202") && async_error.contains("非最终"),
        "{async_error}"
    );
    assert_eq!(storage.get("async.json").unwrap().unwrap(), b"old-async");

    assert_eq!(
        storage
            .put_if_version("race.json", b"mine-race", Some("\"v1\""))
            .unwrap(),
        ConditionalPut::Conflict
    );
    assert_eq!(storage.get("race.json").unwrap().unwrap(), b"other-race");

    let requests = server.requests();
    for path in [
        "/dav/ok.json",
        "/dav/changed.json",
        "/dav/gone.json",
        "/dav/async.json",
        "/dav/race.json",
    ] {
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.method == "PUT" && request.path == path)
                .count(),
            1,
            "条件写只允许执行一次 PUT：{path}"
        );
    }
}

#[test]
fn webdav_redirects_are_rejected_without_forwarding_credentials() {
    let target_hits = Arc::new(AtomicUsize::new(0));
    let target_hits_handler = target_hits.clone();
    let target = MockServer::start(move |_| {
        target_hits_handler.fetch_add(1, Ordering::SeqCst);
        MockResponse::new(200).body("stolen")
    });
    let target_url = target.base_url("/steal");
    let server = MockServer::start(move |_| MockResponse::new(302).header("Location", &target_url));
    let storage =
        WebDavStorage::new(&server.base_url("/dav/"), "alice", "redirect-secret").unwrap();
    let error = storage.get("a.json").unwrap_err().to_string();
    assert!(error.contains("重定向"), "{error}");
    assert!(!error.contains("redirect-secret"));
    assert_eq!(server.requests().len(), 1);
    assert_eq!(target_hits.load(Ordering::SeqCst), 0);
}

#[test]
fn webdav_rate_limit_retries_are_bounded_and_recover() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_handler = calls.clone();
    let server = MockServer::start(move |request| {
        let count = calls_handler.fetch_add(1, Ordering::SeqCst);
        if request.method == "GET" && request.path == "/dav/retry.json" && count < 2 {
            return MockResponse::new(429).header("Retry-After", "0");
        }
        MockResponse::new(200).body("recovered")
    });
    let storage = WebDavStorage::new(&server.base_url("/dav/"), "u", "p").unwrap();
    assert_eq!(storage.get("retry.json").unwrap().unwrap(), b"recovered");
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    let always_calls = Arc::new(AtomicUsize::new(0));
    let always_handler = always_calls.clone();
    let limited = MockServer::start(move |_| {
        always_handler.fetch_add(1, Ordering::SeqCst);
        MockResponse::new(429).header("Retry-After", "0")
    });
    let limited_storage = WebDavStorage::new(&limited.base_url("/dav/"), "u", "p").unwrap();
    let error = limited_storage.get("never.json").unwrap_err().to_string();
    assert!(error.contains("429"), "{error}");
    assert_eq!(
        always_calls.load(Ordering::SeqCst),
        4,
        "默认为首次 + 3 次有界重试"
    );
    assert!(limited.requests().len() == 4);
}

#[test]
fn webdav_propfind_listing_handles_nesting_missing_and_truncated_xml_without_writes() {
    let server = MockServer::start(|request| {
        if request.method != "PROPFIND" {
            return MockResponse::new(405);
        }
        let depth = request.headers.get("depth").map(String::as_str);
        match (request.path.as_str(), depth) {
            ("/dav/", Some("0")) => MockResponse::new(207).body(
                r#"<?xml version="1.0"?><D:multistatus xmlns:D="DAV:"><D:response><D:href>/dav/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"#,
            ),
            ("/dav/devices/", Some("1")) => MockResponse::new(207).body(
                r#"<D:multistatus xmlns:D="DAV:">
<D:response><D:href>/dav/devices/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
<D:response><D:href>/dav/devices/dev_a/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
<D:response><D:href>/dav/library.json</D:href><D:propstat><D:prop><D:resourcetype/></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
</D:multistatus>"#,
            ),
            ("/dav/devices/dev_a/", Some("1")) => MockResponse::new(207).body(
                r#"<D:multistatus xmlns:D="DAV:">
<D:response><D:href>/dav/devices/dev_a/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
<D:response><D:href>/dav/devices/dev%5Fa/progress.json</D:href><D:propstat><D:prop><D:resourcetype/></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
</D:multistatus>"#,
            ),
            ("/dav/truncated/", Some("1")) => MockResponse::new(207).body(
                r#"<D:multistatus xmlns:D="DAV:"><D:response><D:href>/dav/truncated/a.html</D:href>"#,
            ),
            ("/dav/escape/", Some("1")) => MockResponse::new(207).body(
                r#"<D:multistatus xmlns:D="DAV:"><D:response><D:href>http://evil.example/steal</D:href><D:propstat><D:prop><D:resourcetype/></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"#,
            ),
            ("/dav/missing/", Some("1")) => MockResponse::new(404),
            _ => MockResponse::new(404),
        }
    });
    let storage = WebDavStorage::new(&server.base_url("/dav/"), "u", "p").unwrap();
    storage.test_connection().unwrap();
    assert_eq!(
        storage.list("devices/").unwrap(),
        vec!["devices/dev_a/progress.json".to_string()]
    );
    assert!(storage.list("missing/").unwrap().is_empty());
    let truncated = storage.list("truncated/").unwrap_err().to_string();
    assert!(
        truncated.contains("截断") || truncated.contains("XML"),
        "{truncated}"
    );
    let escaped = storage.list("escape/").unwrap_err().to_string();
    assert!(escaped.contains("跨源"), "{escaped}");
    let requests = server.requests();
    assert!(requests.iter().all(|request| request.method == "PROPFIND"));
    assert_eq!(
        requests
            .first()
            .unwrap()
            .headers
            .get("depth")
            .map(String::as_str),
        Some("0")
    );
}

#[test]
fn webdav_weak_etag_without_lock_refuses_conditional_write() {
    let server = MockServer::start(|request| match request.method.as_str() {
        "GET" => MockResponse::new(200)
            .header("ETag", "W/\"weak-1\"")
            .body("old-body"),
        "LOCK" => MockResponse::new(405),
        _ => MockResponse::new(500),
    });
    let storage = WebDavStorage::new(&server.base_url("/dav/"), "u", "p").unwrap();
    let version = storage.get_with_version("a.json").unwrap().unwrap();
    assert!(version.version.starts_with("lock-sha256:"));
    let error = storage
        .put_if_version("a.json", b"new-body", Some(&version.version))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("写锁") || error.contains("不支持"),
        "{error}"
    );
    let requests = server.requests();
    assert!(requests.iter().all(|request| request.method != "PUT"));
    assert!(requests.iter().any(|request| request.method == "LOCK"));
}

#[test]
fn webdav_missing_connection_directory_does_not_create_and_reports_error() {
    let server = MockServer::start(|request| {
        if request.method == "PROPFIND" && request.path == "/dav/" {
            MockResponse::new(404)
        } else {
            MockResponse::new(200)
        }
    });
    let storage = WebDavStorage::new(&server.base_url("/dav/"), "u", "p").unwrap();
    let error = storage.test_connection().unwrap_err().to_string();
    assert!(error.contains("不存在") && error.contains("404"), "{error}");
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "PROPFIND");
}

#[test]
fn webdav_long_retry_after_is_returned_without_shortening_or_sleeping() {
    let server = MockServer::start(|_| MockResponse::new(429).header("Retry-After", "240"));
    let storage = WebDavStorage::new(&server.base_url("/dav/"), "alice", "example").unwrap();
    let error = storage.get("library.json").unwrap_err();
    assert_eq!(error.cloud_sync_retry_after(), Some(Duration::from_secs(240)));
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn webdav_bounded_accounts_diagnostics_retry_bytes_and_chunked_exact_boundary() {
    let diagnostic = b"missing-diagnostic-body".to_vec();
    let diagnostic_len = diagnostic.len() as u64;
    let server = MockServer::start(move |request| match request.path.as_str() {
        "/dav/missing-body" => MockResponse::new(404).body(diagnostic.clone()),
        _ => MockResponse::new(404),
    });
    let storage = WebDavStorage::new(&server.base_url("/dav/"), "u", "p").unwrap();
    let missing = storage
        .get_bounded_accounted("missing-body", diagnostic_len)
        .unwrap();
    assert_eq!(
        missing,
        BoundedRead {
            object: BoundedObject::Missing,
            bytes_read: diagnostic_len
        }
    );
    let deferred = storage.get_bounded_accounted("missing-body", 5).unwrap();
    assert_eq!(
        deferred,
        BoundedRead {
            object: BoundedObject::Deferred { bytes_read: 5 },
            bytes_read: 5
        }
    );

    let full = b"0123456789".to_vec();
    for (path, budget, expect_found) in [
        ("/dav/partial-big", 14, true),
        ("/dav/partial-small", 10, false),
    ] {
        let calls = Arc::new(AtomicUsize::new(0));
        let handler_calls = calls.clone();
        let value = full.clone();
        let server = MockServer::start(move |request| {
            if request.path == path {
                let attempt = handler_calls.fetch_add(1, Ordering::SeqCst);
                let response = MockResponse::new(200).body(value.clone());
                return if attempt == 0 {
                    response.truncated(4)
                } else {
                    response
                };
            }
            MockResponse::new(404)
        });
        let storage = WebDavStorage::new(&server.base_url("/dav/"), "u", "p").unwrap();
        let read = storage.get_bounded_accounted(path.trim_start_matches("/dav/"), budget).unwrap();
        if expect_found {
            assert_eq!(
                read,
                BoundedRead {
                    object: BoundedObject::Found(full.clone()),
                    bytes_read: 14
                },
                "前一次已读 4 字节必须计入同次预算"
            );
            assert_eq!(calls.load(Ordering::SeqCst), 2);
        } else {
            assert_eq!(
                read.object,
                BoundedObject::Deferred { bytes_read: 4 }
            );
            assert_eq!(read.bytes_read, 4);
        }
    }

    let chunk_body = full.clone();
    let server = MockServer::start(move |_| MockResponse::new(200).body(chunk_body.clone()).chunked());
    let storage = WebDavStorage::new(&server.base_url("/dav/"), "u", "p").unwrap();
    let read = storage.get_bounded_accounted("exact", 10).unwrap();
    assert_eq!(
        read,
        BoundedRead {
            object: BoundedObject::Found(full),
            bytes_read: 10
        }
    );
}

#[test]
fn webdav_bounded_get_respects_limit_and_reports_missing() {
    let server = MockServer::start(|request| match request.path.as_str() {
        "/dav/small" => MockResponse::new(200).body(b"12345".to_vec()),
        "/dav/large" => MockResponse::new(200).body(vec![b'x'; 8192]),
        _ => MockResponse::new(404),
    });
    let storage = WebDavStorage::new(&server.base_url("/dav/"), "u", "p").unwrap();
    assert_eq!(
        storage.get_bounded("small", 5).unwrap(),
        BoundedObject::Found(b"12345".to_vec())
    );
    assert_eq!(
        storage.get_bounded("small", 4).unwrap(),
        BoundedObject::TooLarge { bytes_read: 0 }
    );
    assert_eq!(
        storage.get_bounded("large", 100).unwrap(),
        BoundedObject::TooLarge { bytes_read: 0 }
    );
    assert_eq!(
        storage.get_bounded("absent", 100).unwrap(),
        BoundedObject::Missing
    );
}
