//! 测试用本机回环 WebDAV 模拟：强 ETag 条件写、PROPFIND、只读测试与请求记录。

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Clone)]
struct Entry {
    body: Vec<u8>,
    etag: String,
}

#[derive(Default)]
struct State {
    files: BTreeMap<String, Entry>,
    dirs: BTreeSet<String>,
    denied_prefixes: BTreeMap<String, u16>,
    denied_exact: BTreeMap<String, u16>,
    version: u64,
    requests: Vec<(String, String)>,
    fault: Option<(u16, Option<u64>)>,
    sticky_header_fault: Option<u16>,
    next_header_gate: Option<(mpsc::SyncSender<()>, mpsc::Receiver<()>)>,
}

pub struct MockDav {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<State>>,
    handle: Option<JoinHandle<()>>,
}

impl MockDav {
    pub fn start() -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(State::default()));
        let stop_thread = stop.clone();
        let state_thread = state.clone();
        let handle = thread::spawn(move || {
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                        if let Some(request) = read_request(&mut stream) {
                            let response = handle_request(&request, &state_thread);
                            let _ = write_response(&mut stream, &response);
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
            state,
            handle: Some(handle),
        }
    }

    pub fn base_url(&self) -> String {
        format!("http://{}/dav/", self.addr)
    }

    pub fn insert_raw(&self, key: &str, body: &[u8]) {
        let mut state = self.state.lock().unwrap();
        state.version += 1;
        let etag = format!("\"{}\"", state.version);
        state.files.insert(
            key.to_string(),
            Entry {
                body: body.to_vec(),
                etag,
            },
        );
    }

    pub fn get_raw(&self, key: &str) -> Option<Vec<u8>> {
        self.state
            .lock()
            .unwrap()
            .files
            .get(key)
            .map(|entry| entry.body.clone())
    }

    pub fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        self.state
            .lock()
            .unwrap()
            .files
            .iter()
            .map(|(key, entry)| (key.clone(), entry.body.clone()))
            .collect()
    }

    pub fn create_dir(&self, key: &str) {
        self.state
            .lock()
            .unwrap()
            .dirs
            .insert(key.trim_matches('/').to_string());
    }

    pub fn deny_prefix(&self, prefix: &str, status: u16) {
        self.state
            .lock()
            .unwrap()
            .denied_prefixes
            .insert(prefix.trim_matches('/').to_string(), status);
    }

    pub fn deny_exact(&self, key: &str, status: u16) {
        self.state
            .lock()
            .unwrap()
            .denied_exact
            .insert(key.trim_matches('/').to_string(), status);
    }

    #[allow(dead_code)]
    pub fn fail_next_header(&self, status: u16, retry_after: Option<u64>) {
        self.state.lock().unwrap().fault = Some((status, retry_after));
    }

    #[allow(dead_code)]
    pub fn fail_header_until_cleared(&self, status: u16) {
        self.state.lock().unwrap().sticky_header_fault = Some(status);
    }

    #[allow(dead_code)]
    pub fn hold_next_header(&self) -> (mpsc::Receiver<()>, mpsc::SyncSender<()>) {
        let (arrived, heard) = mpsc::sync_channel(1);
        let (unblock, resume) = mpsc::sync_channel(1);
        self.state.lock().unwrap().next_header_gate = Some((arrived, resume));
        (heard, unblock)
    }

    pub fn requests(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().requests.clone()
    }
}

impl Drop for MockDav {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

struct Request {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Response {
    fn new(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }
    fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }
    fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut buffer = Vec::new();
    let mut temp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break pos;
        }
        let read = stream.read(&mut temp).ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&temp[..read]);
        if buffer.len() > 512 * 1024 {
            return None;
        }
    };
    let text = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = text.split("\r\n");
    let mut parts = lines.next()?.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let path = target.split('?').next().unwrap_or("").to_string();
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
            break;
        }
        body.extend_from_slice(&temp[..read]);
    }
    body.truncate(content_length);
    Some(Request {
        method,
        path,
        headers,
        body,
    })
}

fn write_response(stream: &mut TcpStream, response: &Response) {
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
    let _ = stream.flush();
}

fn key_from_path(path: &str) -> String {
    path.strip_prefix("/dav/")
        .unwrap_or(path)
        .trim_start_matches('/')
        .to_string()
}

fn handle_request(request: &Request, shared: &Arc<Mutex<State>>) -> Response {
    let mut state = shared.lock().unwrap();
    state
        .requests
        .push((request.method.clone(), request.path.clone()));
    let key = key_from_path(&request.path);
    let normalized_key = key.trim_matches('/').to_string();
    if let Some(status) = state.denied_exact.get(&normalized_key) {
        return Response::new(*status);
    }
    if let Some(status) = state
        .denied_prefixes
        .iter()
        .find(|(prefix, _)| {
            prefix.is_empty()
                || normalized_key == **prefix
                || normalized_key.starts_with(&format!("{prefix}/"))
        })
        .map(|(_, status)| *status)
    {
        return Response::new(status);
    }
    if request.method == "GET" && key == "library.json" {
        if let Some((arrived, resume)) = state.next_header_gate.take() {
            drop(state);
            let _ = arrived.send(());
            let _ = resume.recv_timeout(Duration::from_secs(3));
            state = shared.lock().unwrap();
        }
        if let Some((status, retry_after)) = state.fault.take() {
            let mut response = Response::new(status);
            if let Some(delay) = retry_after {
                response = response.header("Retry-After", delay.to_string());
            }
            return response;
        }
        if let Some(status) = state.sticky_header_fault {
            return Response::new(status);
        }
    }
    match request.method.as_str() {
        "GET" => match state.files.get(&key) {
            Some(entry) => Response::new(200)
                .header("ETag", entry.etag.clone())
                .body(entry.body.clone()),
            None => Response::new(404),
        },
        "PUT" => {
            if request.headers.get("if-none-match").map(String::as_str) == Some("*")
                && state.files.contains_key(&key)
            {
                return Response::new(412);
            }
            if let Some(expected) = request.headers.get("if-match") {
                let matches = state
                    .files
                    .get(&key)
                    .is_some_and(|entry| entry.etag == *expected);
                if !matches {
                    return Response::new(412);
                }
            }
            let existed = state.files.contains_key(&key);
            state.version += 1;
            let etag = format!("\"{}\"", state.version);
            state.files.insert(
                key,
                Entry {
                    body: request.body.clone(),
                    etag: etag.clone(),
                },
            );
            Response::new(if existed { 204 } else { 201 }).header("ETag", etag)
        }
        "MKCOL" => {
            state.version += 1;
            state.dirs.insert(normalized_key);
            Response::new(201)
        }
        "PROPFIND" => {
            let dir = normalized_key;
            let base = if dir.is_empty() {
                String::new()
            } else {
                format!("{dir}/")
            };
            let mut child_dirs = BTreeSet::new();
            let mut child_files = BTreeSet::new();
            for file_key in state.files.keys() {
                if file_key.ends_with('/') {
                    continue;
                }
                let Some(rest) = file_key.strip_prefix(&base) else {
                    continue;
                };
                if rest.is_empty() {
                    continue;
                }
                if let Some((first, _)) = rest.split_once('/') {
                    if !first.is_empty() {
                        child_dirs.insert(first.to_string());
                    }
                } else {
                    child_files.insert(rest.to_string());
                }
            }
            for stored in &state.dirs {
                if stored == &dir || stored.is_empty() {
                    continue;
                }
                let rest = if base.is_empty() {
                    Some(stored.as_str())
                } else {
                    stored.strip_prefix(&base)
                };
                let Some(rest) = rest else { continue };
                if rest.is_empty() {
                    continue;
                }
                if let Some((first, _)) = rest.split_once('/') {
                    if !first.is_empty() {
                        child_dirs.insert(first.to_string());
                    }
                } else {
                    child_dirs.insert(rest.to_string());
                }
            }
            let mut items = String::new();
            items.push_str(&format!(
                "<D:response><D:href>/dav/{}</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>",
                if dir.is_empty() {
                    String::new()
                } else {
                    format!("{dir}/")
                }
            ));
            if request.headers.get("depth").map(String::as_str) != Some("0") {
                for child in child_dirs {
                    items.push_str(&format!(
                        "<D:response><D:href>/dav/{base}{child}/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
                    ));
                }
                for file in child_files {
                    items.push_str(&format!(
                        "<D:response><D:href>/dav/{base}{file}</D:href><D:propstat><D:prop><D:resourcetype/></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
                    ));
                }
            }
            Response::new(207).body(format!(
                "<?xml version=\"1.0\"?><D:multistatus xmlns:D=\"DAV:\">{items}</D:multistatus>"
            ))
        }
        "LOCK" | "UNLOCK" => Response::new(405),
        _ => Response::new(405),
    }
}
