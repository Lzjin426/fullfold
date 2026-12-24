//! Host 侧冒烟：直接调用同步只读会话，核对 Python 测试服务生成的对象与 Rust 校验互通。
//!
//! 用法：`cargo run -p fullfold-android-ffi --example read_remote -- <base_url> <prefix> <dest_dir> [timeout_ms]`

use fullfold_android_ffi::{ReadConfig, ReadSession};
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let base_url = args.next().expect("base_url");
    let prefix = args.next().expect("prefix");
    let dest = PathBuf::from(args.next().expect("dest_dir"));
    let timeout_ms: u32 = args
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(4000);
    let session = ReadSession::new(ReadConfig {
        base_url,
        prefix,
        timeout_ms,
        auth_token: None,
        api_style: "path".to_string(),
    })
    .expect("创建会话失败");
    let page = session.fetch_catalog(0, 8).expect("读取目录失败");
    println!(
        "head.seq={} commit={} tree={} entries={} items={} requests={} elapsed={}ms",
        page.head.seq,
        page.commit_sha,
        page.tree_sha,
        page.entries_total,
        page.items_total,
        page.requests,
        page.elapsed_ms
    );
    for item in &page.items {
        println!(
            "item {} | {} | kind={} | item_sha={} | verified={}",
            item.id, item.title, item.kind, item.item_sha256, item.verified
        );
        let media = session
            .fetch_media(item.id.clone(), dest.to_string_lossy().into_owned())
            .expect("读取媒体失败");
        let written = std::fs::read(&media.path).expect("读取落盘文件失败");
        assert_eq!(written.len() as u64, media.bytes);
        println!(
            "  media {} | {} bytes | {} | sha={} | verified={} | requests={} | elapsed={}ms",
            media.path, media.bytes, media.mime, media.sha256, media.verified, media.requests, media.elapsed_ms
        );
    }
}
