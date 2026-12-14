//! 测试专用宿主：启动真实 `fullfold-bridge` + 真实 `fullfold-core` 临时图库。
//!
//! 只给自动化联调测试用（`extension/test/realBridge.e2e.ts` 会 `cargo build --example`
//! 后拉起本进程），不属于产品运行时。与桌面端的差别只有两处：
//! 1. 绑定 `127.0.0.1:0`（内核分配随机端口），绝不占用 47800–47809；
//! 2. 状态由刚打开的空图库实时计算，不经过 GPUI。
//!
//! 环境变量：
//! - `FULLFOLD_BRIDGE_LIB`：图库根目录（必填，测试传系统临时目录下的隔离路径）；
//! - `FULLFOLD_BRIDGE_CODE`：6 位配对码（缺省随机生成）；
//! - `FULLFOLD_BRIDGE_TOKEN`：token 文件路径（缺省 `<库>/.fullfold/bridge.json`）；
//! - `FULLFOLD_BRIDGE_EDITION`：身份标签（`release` / `dev`，缺省 `release`）。
//!
//! 启动后向 stdout 打印一行 JSON（端口 / 配对码 / 库 ID / 测试文件夹 ID），
//! 随后逐行读取 stdin：`approve` / `reject` 用于处理方案 A 待确认配对请求并回写
//! 一行 JSON 事件；读到 EOF 优雅退出。

use std::io::{self, BufRead, Write};
use std::time::Duration;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;

use fullfold_bridge::{
    BridgeConfig, BridgeFolder, BridgeStatus, CaptureRequest, StatusProvider, generate_pair_code,
    is_valid_pair_code, start, token_path_for, PROTOCOL_VERSION,
};
use fullfold_core::{Backend, Fullfold, ScopeFilter};

/// 状态提供者：从真实核心库取库 ID、收件箱计数、剪藏文件夹与标签。
struct HarnessProvider {
    backend: Arc<Fullfold>,
}

impl StatusProvider for HarnessProvider {
    fn status(&self) -> BridgeStatus {
        let library = Some(self.backend.info().id);
        let inbox = self.backend.counts().map(|c| c.inbox).unwrap_or(0);
        let folders = self
            .backend
            .folders_for(Some(ScopeFilter::Clips))
            .unwrap_or_default()
            .into_iter()
            .map(|folder| BridgeFolder {
                id: folder.id,
                name: folder.name,
                parent: folder.parent,
                color: folder.color,
            })
            .collect();
        let tags = self
            .backend
            .tags_for(Some(ScopeFilter::Clips))
            .unwrap_or_default()
            .into_iter()
            .map(|tag| tag.name)
            .collect();
        BridgeStatus {
            library,
            inbox,
            folders,
            tags,
        }
    }

    fn check_url(&self, url: &str) -> Option<String> {
        self.backend.find_by_source_url(url).ok().flatten()
    }
}

fn main() {
    let library_root = std::env::var("FULLFOLD_BRIDGE_LIB")
        .expect("缺少 FULLFOLD_BRIDGE_LIB：测试必须传入隔离的临时图库目录");
    let code = std::env::var("FULLFOLD_BRIDGE_CODE").unwrap_or_else(|_| generate_pair_code());
    assert!(is_valid_pair_code(&code), "配对码必须是 6 位数字：{code}");

    let backend = Arc::new(Fullfold::open(&library_root).expect("打开临时图库失败"));
    // 建一个测试文件夹：扩展载荷里的 folders 只接受真实存在的 ID，联调才能验证归类落盘。
    let folder = backend
        .create_folder_in("联调文件夹", None, ScopeFilter::Clips)
        .expect("创建测试文件夹失败");
    let info = backend.info();

    let (capture_tx, capture_rx) = mpsc::channel::<CaptureRequest>();

    let provider: Arc<dyn StatusProvider> = Arc::new(HarnessProvider {
        backend: backend.clone(),
    });
    let edition = std::env::var("FULLFOLD_BRIDGE_EDITION").unwrap_or_else(|_| "release".to_string());
    let config = BridgeConfig::new(code.clone(), capture_tx, provider)
        .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
        .with_token_path(token_path_for(&library_root))
        .with_edition(edition.clone())
        .with_pair_request_cooldown(Duration::from_millis(0));

    let mut handle = start(config).expect("启动本地桥失败");

    let capture_backend = backend.clone();
    thread::Builder::new()
        .name("harness-capture".into())
        .spawn(move || {
            while let Ok(request) = capture_rx.recv() {
                let mut progress = |_| {};
                let result = capture_backend
                    .save_capture(&request.payload, &mut progress)
                    .map_err(|error| error.to_string());
                let _ = request.reply.send(result);
            }
        })
        .expect("启动捕获线程失败");

    let hello = serde_json::json!({
        "port": handle.addr().port(),
        "code": code,
        "protocol": PROTOCOL_VERSION,
        "edition": edition,
        "library": info.id,
        "library_name": info.name,
        "root": info.root.display().to_string(),
        "folder_id": folder.id,
    });
    println!("{hello}");
    let _ = io::stdout().flush();

    // 逐行处理测试命令；读到 EOF 后停止 accept 线程，让进程正常退出。
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let command = line.trim();
        let event = match command {
            "approve" => {
                let ok = handle
                    .pending_pair_request()
                    .and_then(|request| handle.approve_pair_request(&request.request_id).ok())
                    .is_some();
                serde_json::json!({"event": "approve", "ok": ok})
            }
            "reject" => {
                let ok = handle
                    .pending_pair_request()
                    .is_some_and(|request| handle.reject_pair_request(&request.request_id).is_ok());
                serde_json::json!({"event": "reject", "ok": ok})
            }
            "" => continue,
            _ => serde_json::json!({"event": "ignored"}),
        };
        println!("{event}");
        let _ = io::stdout().flush();
    }
    handle.stop();
}
