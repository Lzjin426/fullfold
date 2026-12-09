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
//! - `FULLFOLD_BRIDGE_VIDEO`：`1` 时开启视频上传总开关；
//! - `FULLFOLD_BRIDGE_TOKEN`：token 文件路径（缺省 `<库>/.fullfold/bridge.json`）。
//!
//! 启动后向 stdout 打印一行 JSON（端口 / 配对码 / 库 ID / 测试文件夹 ID / 视频开关），
//! 然后阻塞到 stdin EOF；测试结束关闭子进程 stdin 即可优雅退出。

use std::io::{self, BufRead, Write};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;

use fullfold_bridge::{
    BridgeConfig, BridgeFolder, BridgeStatus, CaptureRequest, StatusProvider, VideoCaptureError,
    VideoCaptureRequest, generate_pair_code, is_valid_pair_code, start, token_path_for,
    PROTOCOL_VERSION,
};
use fullfold_core::{Backend, CoreError, Fullfold, ScopeFilter, staging_dir};

/// 状态提供者：从真实核心库取库 ID、收件箱计数、剪藏文件夹与标签。
struct HarnessProvider {
    backend: Arc<Fullfold>,
    video_enabled: bool,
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
            video_capture_enabled: self.video_enabled,
        }
    }

    fn check_url(&self, url: &str) -> Option<String> {
        self.backend.find_by_source_url(url).ok().flatten()
    }
}

/// 与桌面端 `bg.rs` 的 `video_capture_error` 保持一致：文章不存在 → 404，
/// 容器/平台不支持 → 422，其余 → 500。
fn video_error(error: CoreError) -> VideoCaptureError {
    match error {
        CoreError::NotFound(detail) => VideoCaptureError::ArticleNotFound(detail),
        CoreError::Unsupported(detail) => VideoCaptureError::NotVideo(detail),
        other => VideoCaptureError::Internal(other.to_string()),
    }
}

fn main() {
    let library_root = std::env::var("FULLFOLD_BRIDGE_LIB")
        .expect("缺少 FULLFOLD_BRIDGE_LIB：测试必须传入隔离的临时图库目录");
    let code = std::env::var("FULLFOLD_BRIDGE_CODE").unwrap_or_else(|_| generate_pair_code());
    assert!(is_valid_pair_code(&code), "配对码必须是 6 位数字：{code}");
    let video_enabled = std::env::var("FULLFOLD_BRIDGE_VIDEO").as_deref() == Ok("1");

    let backend = Arc::new(Fullfold::open(&library_root).expect("打开临时图库失败"));
    // 建一个测试文件夹：扩展载荷里的 folders 只接受真实存在的 ID，联调才能验证归类落盘。
    let folder = backend
        .create_folder_in("联调文件夹", None, ScopeFilter::Clips)
        .expect("创建测试文件夹失败");
    let info = backend.info();

    let (capture_tx, capture_rx) = mpsc::channel::<CaptureRequest>();
    let (video_tx, video_rx) = mpsc::channel::<VideoCaptureRequest>();

    let provider: Arc<dyn StatusProvider> = Arc::new(HarnessProvider {
        backend: backend.clone(),
        video_enabled,
    });
    let mut config = BridgeConfig::new(code.clone(), capture_tx, provider)
        .with_bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
        .with_token_path(token_path_for(&library_root));
    if video_enabled {
        config = config.with_video(video_tx, staging_dir(std::path::Path::new(&library_root)));
    }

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

    if video_enabled {
        let video_backend = backend.clone();
        thread::Builder::new()
            .name("harness-video".into())
            .spawn(move || {
                while let Ok(request) = video_rx.recv() {
                    let meta = request.meta;
                    let result = match meta.attach_to.clone() {
                        Some(article_id) => video_backend
                            .attach_video_to_article(
                                &article_id,
                                meta.slot,
                                &meta.name,
                                &request.temp_path,
                            )
                            .map_err(video_error),
                        None => video_backend
                            .save_captured_video(&meta, &request.temp_path)
                            .map_err(video_error),
                    };
                    let _ = request.reply.send(result);
                }
            })
            .expect("启动视频线程失败");
    } else {
        drop(video_rx);
    }

    let hello = serde_json::json!({
        "port": handle.addr().port(),
        "code": code,
        "protocol": PROTOCOL_VERSION,
        "library": info.id,
        "library_name": info.name,
        "root": info.root.display().to_string(),
        "folder_id": folder.id,
        "video": video_enabled,
    });
    println!("{hello}");
    let _ = io::stdout().flush();

    // 等测试关闭 stdin（EOF）后停止 accept 线程，让进程正常退出。
    let mut line = String::new();
    let _ = io::stdin().lock().read_line(&mut line);
    handle.stop();
}
