//! Host 侧 M2 大库基线测量：经真实 FFI 会话读取 10k 合成目录并输出 JSON 指标。
//!
//! 用法：`cargo run -p fullfold-android-ffi --example measure_catalog -- \
//!        <base_url> <prefix> <media_dest_dir> [full_limit] [media_count] [timeout_ms]`
//!
//! 指标：绑定（head/commit/tree）、首屏 `fetch_catalog(0, 8)`、全库分页扫描、
//! 缩略图 `fetch_media`（单条/批量）以及进程峰值工作集（Windows
//! K32GetProcessMemoryInfo / `/proc/self/status` VmHWM 等效）。
//! 示例只做只读 GET 与媒体落盘到给定目录，不修改任何公共 API。

use fullfold_android_ffi::{ReadConfig, ReadSession};
use serde_json::{json, Value};
use std::path::Path;
use std::time::Instant;

#[cfg(windows)]
mod mem {
    use std::ffi::c_void;

    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }

    pub fn snapshot() -> (u64, u64) {
        let mut counters: ProcessMemoryCounters = unsafe { std::mem::zeroed() };
        counters.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
        let ok = unsafe {
            K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut counters,
                std::mem::size_of::<ProcessMemoryCounters>() as u32,
            )
        };
        if ok == 0 {
            return (0, 0);
        }
        (
            counters.peak_working_set_size as u64,
            counters.working_set_size as u64,
        )
    }
}

#[cfg(not(windows))]
mod mem {
    fn read_kb(field: &str) -> u64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|text| {
                text.lines()
                    .find(|line| line.starts_with(field))
                    .and_then(|line| line.split_whitespace().nth(1))
                    .and_then(|value| value.parse::<u64>().ok())
            })
            .map(|kb| kb * 1024)
            .unwrap_or(0)
    }

    pub fn snapshot() -> (u64, u64) {
        (read_kb("VmHWM:"), read_kb("VmRSS:"))
    }
}

fn dir_stats(path: &Path) -> (u64, u64) {
    let mut files = 0u64;
    let mut bytes = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.is_file() {
                files += 1;
                bytes += meta.len();
            }
        }
    }
    (files, bytes)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let base_url = args.next().expect("base_url");
    let prefix = args.next().expect("prefix");
    let dest = args.next().expect("media_dest_dir");
    let full_limit: usize = args
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(10_000);
    let media_count: usize = args
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(8);
    let timeout_ms: u32 = args
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(10_000);

    let (peak0, ws0) = mem::snapshot();
    let config = ReadConfig {
        base_url: base_url.clone(),
        prefix: prefix.clone(),
        timeout_ms,
        auth_token: None,
        api_style: "path".to_string(),
    };

    // 1) 仅绑定：offset 超出总数，只拉 head.json → commit → tree 并校验/解析。
    let bind_started = Instant::now();
    let bind_session = ReadSession::new(config.clone()).expect("创建绑定会话失败");
    let bind_page = bind_session
        .fetch_catalog(1_000_000, 8)
        .expect("绑定 head/commit/tree 失败");
    let bind_ms = bind_started.elapsed().as_millis() as u64;
    let (peak_bind, ws_bind) = mem::snapshot();
    let entries_total = bind_page.entries_total;
    let items_total = bind_page.items_total;
    let tree_sha = bind_page.tree_sha.clone();
    let commit_sha = bind_page.commit_sha.clone();
    drop(bind_session);

    // 2) 首屏目录：新会话 fetch_catalog(0, 8)。先校验 head/commit/tree，再读 8 条 item.json。
    let first_started = Instant::now();
    let session = ReadSession::new(config).expect("创建会话失败");
    let first_page = session.fetch_catalog(0, 8).expect("首屏目录读取失败");
    let first_ms = first_started.elapsed().as_millis() as u64;
    let (peak_first, ws_first) = mem::snapshot();
    let first_item_bytes: u64 = first_page.items.iter().map(|item| item.item_bytes).sum();
    let first_items: Vec<Value> = first_page
        .items
        .iter()
        .map(|item| {
            json!({
                "id": item.id,
                "title": item.title,
                "kind": item.kind,
                "item_bytes": item.item_bytes,
                "item_sha256": item.item_sha256,
            })
        })
        .collect();
    let mut media_ids: Vec<String> = first_page.items.iter().map(|item| item.id.clone()).collect();

    // 3) 全库分页扫描：从首屏之后继续，每页 20 条，直到 full_limit 或 items_total。
    let scan_started = Instant::now();
    let mut scanned_items = first_page.items.len();
    let mut scanned_bytes = first_item_bytes;
    let mut min_item_bytes = first_page
        .items
        .iter()
        .map(|item| item.item_bytes)
        .min()
        .unwrap_or(0);
    let mut max_item_bytes = first_page
        .items
        .iter()
        .map(|item| item.item_bytes)
        .max()
        .unwrap_or(0);
    let mut pages = 1u64;
    let mut offset = first_page.items.len() as u32;
    let limit = (full_limit as u32).min(items_total);
    let mut last_requests = first_page.requests;
    let page_size = 20u32;
    while scanned_items < limit as usize {
        let page = match session.fetch_catalog(offset, page_size) {
            Ok(page) => page,
            Err(error) => {
                eprintln!("全库扫描在 offset={offset} 失败：{error}");
                break;
            }
        };
        if page.items.is_empty() {
            break;
        }
        pages += 1;
        for item in &page.items {
            scanned_items += 1;
            scanned_bytes += item.item_bytes;
            min_item_bytes = min_item_bytes.min(item.item_bytes);
            max_item_bytes = max_item_bytes.max(item.item_bytes);
            if media_ids.len() < media_count {
                media_ids.push(item.id.clone());
            }
        }
        offset += page.items.len() as u32;
        last_requests = page.requests;
    }
    let scan_ms = scan_started.elapsed().as_millis() as u64;
    let (peak_scan, ws_scan) = mem::snapshot();

    // 4) 缩略图：经 fetch_media 读取（每条 item.json + 媒体对象 = 2 请求），落盘到 dest。
    let dest_path = Path::new(&dest);
    let (files_before, bytes_before) = dir_stats(dest_path);
    let requests_before_media = last_requests;
    let media_started = Instant::now();
    let mut media_items = Vec::new();
    let mut media_total_bytes = 0u64;
    for id in media_ids.iter().take(media_count) {
        let single_started = Instant::now();
        match session.fetch_media(id.clone(), dest.to_string()) {
            Ok(file) => {
                let single_ms = single_started.elapsed().as_millis() as u64;
                media_total_bytes += file.bytes;
                media_items.push(json!({
                    "id": file.item_id,
                    "bytes": file.bytes,
                    "mime": file.mime,
                    "sha256": file.sha256,
                    "verified": file.verified,
                    "requests_cumulative": file.requests,
                    "single_ms": single_ms,
                    "ffi_elapsed_ms": file.elapsed_ms,
                    "path": file.path,
                }));
            }
            Err(error) => {
                eprintln!("fetch_media({id}) 失败：{error}");
            }
        }
    }
    let media_ms = media_started.elapsed().as_millis() as u64;
    let (peak_media, ws_media) = mem::snapshot();
    let (files_after, bytes_after) = dir_stats(dest_path);
    let media_requests = session_requests_after_media(&media_items, requests_before_media);
    let (peak_end, ws_end) = mem::snapshot();

    let report = json!({
        "base_url": base_url,
        "prefix": prefix,
        "timeout_ms": timeout_ms,
        "memory": {
            "baseline_peak_ws_bytes": peak0,
            "baseline_ws_bytes": ws0,
            "after_bind_peak_ws_bytes": peak_bind,
            "after_bind_ws_bytes": ws_bind,
            "after_first_screen_peak_ws_bytes": peak_first,
            "after_first_screen_ws_bytes": ws_first,
            "after_full_scan_peak_ws_bytes": peak_scan,
            "after_full_scan_ws_bytes": ws_scan,
            "after_media_peak_ws_bytes": peak_media,
            "after_media_ws_bytes": ws_media,
            "end_peak_ws_bytes": peak_end,
            "end_ws_bytes": ws_end,
            "peak_delta_bytes": peak_end.saturating_sub(peak0),
        },
        "bind": {
            "requests": bind_page.requests,
            "elapsed_ms": bind_ms,
            "entries_total": entries_total,
            "items_total": items_total,
            "commit_sha": commit_sha,
            "tree_sha": tree_sha,
            "page_items": bind_page.items.len(),
        },
        "first_screen": {
            "offset": 0,
            "page_size": 8,
            "requests": first_page.requests,
            "elapsed_ms": first_ms,
            "ffi_elapsed_ms": first_page.elapsed_ms,
            "items": first_page.items.len(),
            "items_total": first_page.items_total,
            "entries_total": first_page.entries_total,
            "item_json_bytes": first_item_bytes,
            "items_detail": first_items,
        },
        "full_scan": {
            "limit_requested": full_limit,
            "items_scanned": scanned_items,
            "items_total": items_total,
            "pages_total": pages,
            "requests": last_requests,
            "elapsed_ms": scan_ms + first_ms,
            "continuation_ms": scan_ms,
            "item_json_bytes": scanned_bytes,
            "item_json_min_bytes": min_item_bytes,
            "item_json_max_bytes": max_item_bytes,
            "item_json_avg_bytes": if scanned_items > 0 { scanned_bytes as f64 / scanned_items as f64 } else { 0.0 },
            "reached_full_catalog": scanned_items as u32 == items_total,
        },
        "media": {
            "items_requested": media_ids.len().min(media_count),
            "items_ok": media_items.len(),
            "requests": media_requests,
            "requests_cumulative": u64::from(requests_before_media) + u64::from(media_requests),
            "elapsed_ms": media_ms,
            "bytes_downloaded": media_total_bytes,
            "disk_files_before": files_before,
            "disk_bytes_before": bytes_before,
            "disk_files_after": files_after,
            "disk_bytes_after": bytes_after,
            "disk_growth_bytes": bytes_after.saturating_sub(bytes_before),
            "items": media_items,
        },
        "note": "memory fields: Windows PeakWorkingSetSize/WorkingSetSize via K32GetProcessMemoryInfo; non-Windows VmHWM/VmRSS",
    });
    println!("{}", serde_json::to_string_pretty(&report).expect("序列化报告失败"));
}

fn session_requests_after_media(media_items: &[Value], before: u32) -> u32 {
    media_items
        .last()
        .and_then(|item| item["requests_cumulative"].as_u64())
        .map(|value| (value as u32).saturating_sub(before))
        .unwrap_or(0)
}
