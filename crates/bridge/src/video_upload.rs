//! `POST /v1/capture/video`：网页视频原始字节上传（协议 v3）。
//!
//! 与其他路由不同，这里在读 body 之前就完成鉴权与全部 header 校验；
//! 通过后把 body 分块流式写入库 staging 目录下的临时文件，不整体读进内存，
//! 写完再经 channel 交给 app 落库并同步等待结果。
//!
//! 仓库没有统一日志设施，关键节点沿用 app 现有的 `eprintln!` 方式输出到标准错误。

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::http::{
    CAPTURE_REPLY_TIMEOUT, ServerState, authorized, header, report_json, write_json,
};
use crate::wire;
use crate::{MAX_VIDEO_BODY_BYTES, VideoCaptureError, VideoCaptureRequest};

/// 路由路径。
pub(crate) const VIDEO_CAPTURE_PATH: &str = "/v1/capture/video";

/// 流式写临时文件时每次读取的块大小。
const CHUNK_BYTES: usize = 256 * 1024;
/// 提前拒绝后最多丢弃多少未读 body，帮助浏览器读到错误响应而不是连接被重置。
const DISCARD_MAX_BYTES: u64 = 16 * 1024 * 1024;
/// 提前拒绝后丢弃未读 body 的最长等待时间。
const DISCARD_TIMEOUT: Duration = Duration::from_secs(1);
/// 日志里 URL（已去掉查询串）的最大字符数。
const LOG_URL_MAX_CHARS: usize = 120;

/// 处理一次视频上传；调用时只读完了请求行与 header。
pub(crate) fn handle(
    stream: &mut TcpStream,
    reader: &mut BufReader<TcpStream>,
    state: &ServerState,
    headers: &[(String, String)],
) -> io::Result<()> {
    if !authorized(headers, &state.tokens) {
        eprintln!("BRIDGE video upload rejected: bad token");
        return reject(stream, reader, 401, json!({"error": "bad_token"}));
    }
    // 服务端兜底门控：总开关关闭时直接 403，读完 header 就返回，零磁盘写入。
    if !state.status.status().video_capture_enabled {
        eprintln!("BRIDGE video upload rejected: video capture disabled");
        return reject(stream, reader, 403, json!({"error": "video_capture_disabled"}));
    }
    let declared = header(headers, "content-length")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    if declared == 0 {
        eprintln!("BRIDGE video upload rejected: missing Content-Length");
        return reject(
            stream,
            reader,
            400,
            json!({"error": "missing_content_length"}),
        );
    }
    if declared > MAX_VIDEO_BODY_BYTES {
        eprintln!("BRIDGE video upload rejected: {declared} bytes exceeds {MAX_VIDEO_BODY_BYTES}");
        return reject(stream, reader, 413, json!({"error": "too_large"}));
    }
    let Some(mut meta) = header(headers, "x-fullfold-meta").and_then(wire::parse_video_meta) else {
        eprintln!("BRIDGE video upload rejected: missing or invalid X-Fullfold-Meta");
        return reject(stream, reader, 400, json!({"error": "bad_meta"}));
    };
    meta.content_type = header(headers, "content-type")
        .unwrap_or_default()
        .to_string();

    let has_library = state.status.status().library.is_some();
    let Some((video_tx, temp_dir)) = state.video.as_ref().filter(|_| has_library) else {
        eprintln!("BRIDGE video upload rejected: no library");
        return reject(stream, reader, 409, json!({"error": "no_library"}));
    };

    eprintln!(
        "BRIDGE video upload start: {declared} bytes, page={}, video={}",
        truncate_for_log(&meta.page_url),
        truncate_for_log(&meta.video_url)
    );
    let started = Instant::now();
    let temp_path = match receive_to_temp(reader, temp_dir, declared) {
        Ok(path) => path,
        Err(UploadError::Interrupted { received, error }) => {
            eprintln!(
                "BRIDGE video upload interrupted: received {received}/{declared} bytes ({error}); temp file removed"
            );
            return write_json(stream, 400, &json!({"error": "incomplete_body"}));
        }
        Err(UploadError::Write(error)) => {
            eprintln!("BRIDGE video upload failed writing temp file: {error}");
            // 走 reject：先回 500 再把剩余 body 丢掉，浏览器才不会看到 RST。
            return reject(
                stream,
                reader,
                500,
                json!({"error": "internal", "detail": error.to_string()}),
            );
        }
    };
    eprintln!(
        "BRIDGE video upload received: {declared} bytes in {} ms",
        started.elapsed().as_millis()
    );

    let (reply, response) = mpsc::sync_channel(1);
    let request = VideoCaptureRequest {
        meta,
        temp_path: temp_path.clone(),
        reply,
    };
    if video_tx.send(request).is_err() {
        let _ = fs::remove_file(&temp_path);
        eprintln!("BRIDGE video capture failed: app channel closed");
        return write_json(stream, 500, &json!({"error": "internal"}));
    }
    let outcome = response.recv_timeout(CAPTURE_REPLY_TIMEOUT);
    // 超时说明核心库可能仍在处理该文件：不抢删，交给核心库收尾（打开库时也会清空 staging）。
    let app_finished = !matches!(outcome, Err(RecvTimeoutError::Timeout));
    if app_finished {
        // 核心库成功时已移走、失败时已删除；这里只兜底清理残留。
        let _ = fs::remove_file(&temp_path);
    }
    let (status, body) = reply_response(outcome);
    write_json(stream, status, &body)
}

/// 把 app 回复映射成 HTTP 状态码与 JSON，并记录落库结果。
fn reply_response(
    outcome: Result<Result<fullfold_core::CaptureReport, VideoCaptureError>, RecvTimeoutError>,
) -> (u16, Value) {
    match outcome {
        Ok(Ok(report)) => {
            eprintln!(
                "BRIDGE video capture saved: accepted={}, duplicates={}, items={:?}",
                report.accepted, report.duplicates, report.items
            );
            (200, report_json(&report))
        }
        Ok(Err(VideoCaptureError::NotVideo(detail))) => {
            eprintln!("BRIDGE video capture rejected: not a video ({detail})");
            (422, json!({"error": "not_video", "detail": detail}))
        }
        Ok(Err(VideoCaptureError::UnsupportedPlatform(detail))) => {
            eprintln!("BRIDGE video capture rejected: unsupported platform ({detail})");
            (
                422,
                json!({"error": "unsupported_platform", "detail": detail}),
            )
        }
        Ok(Err(VideoCaptureError::ArticleNotFound(detail))) => {
            eprintln!("BRIDGE video capture rejected: article not found ({detail})");
            (404, json!({"error": "article_not_found", "detail": detail}))
        }
        Ok(Err(VideoCaptureError::Internal(detail))) => {
            eprintln!("BRIDGE video capture failed: {detail}");
            (500, json!({"error": "internal", "detail": detail}))
        }
        Err(RecvTimeoutError::Timeout) => {
            eprintln!("BRIDGE video capture failed: app reply timed out");
            (500, json!({"error": "internal", "detail": "timeout"}))
        }
        Err(RecvTimeoutError::Disconnected) => {
            eprintln!("BRIDGE video capture failed: app dropped the request");
            (500, json!({"error": "internal"}))
        }
    }
}

enum UploadError {
    /// 客户端断开、超时或发送不足 `Content-Length`。
    Interrupted { received: u64, error: String },
    /// 创建或写入临时文件失败（磁盘满、无权限等）。
    Write(io::Error),
}

/// 把 `declared` 字节的 body 分块写入 `temp_dir` 下的新临时文件；失败时删除该文件。
fn receive_to_temp(
    reader: &mut BufReader<TcpStream>,
    temp_dir: &Path,
    declared: u64,
) -> Result<PathBuf, UploadError> {
    fs::create_dir_all(temp_dir).map_err(UploadError::Write)?;
    let path = temp_dir.join(format!("upload-{}.part", random_hex()));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(UploadError::Write)?;
    let result = copy_exact(reader, file, declared);
    if result.is_err() {
        let _ = fs::remove_file(&path);
    }
    result.map(|()| path)
}

fn copy_exact(
    reader: &mut BufReader<TcpStream>,
    file: File,
    declared: u64,
) -> Result<(), UploadError> {
    let mut writer = BufWriter::with_capacity(CHUNK_BYTES, file);
    let mut buf = vec![0u8; CHUNK_BYTES];
    let mut received = 0u64;
    while received < declared {
        let want = (declared - received).min(CHUNK_BYTES as u64) as usize;
        let read = match reader.read(&mut buf[..want]) {
            Ok(0) => {
                return Err(UploadError::Interrupted {
                    received,
                    error: "connection closed".to_string(),
                });
            }
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(UploadError::Interrupted {
                    received,
                    error: error.to_string(),
                });
            }
        };
        writer.write_all(&buf[..read]).map_err(UploadError::Write)?;
        received += read as u64;
    }
    writer.flush().map_err(UploadError::Write)
}

/// 提前拒绝：先写错误响应并半关闭写端，再在限额内丢弃未读 body（不落盘）。
///
/// 浏览器还在上传时直接关连接会触发 RST，fetch 只能看到网络错误；尽量让它读到状态码。
fn reject(
    stream: &mut TcpStream,
    reader: &mut BufReader<TcpStream>,
    status: u16,
    body: Value,
) -> io::Result<()> {
    write_json(stream, status, &body)?;
    let _ = stream.shutdown(Shutdown::Write);
    let _ = reader.get_ref().set_read_timeout(Some(DISCARD_TIMEOUT));
    let deadline = Instant::now() + DISCARD_TIMEOUT;
    let mut discarded = 0u64;
    let mut buf = [0u8; 16 * 1024];
    while discarded < DISCARD_MAX_BYTES && Instant::now() < deadline {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(read) => discarded += read as u64,
        }
    }
    Ok(())
}

fn random_hex() -> String {
    let mut bytes = [0u8; 8];
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        return format!("{nanos:x}");
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 日志用 URL：去掉 hash 与查询串（签名如 `auth_key` 不论长短都不进日志），
/// 有查询串时追加 `?…`，再按字符数截断。
fn truncate_for_log(url: &str) -> String {
    let without_hash = url.split('#').next().unwrap_or_default();
    let stripped = match without_hash.split_once('?') {
        Some((base, _query)) => format!("{base}?…"),
        None => without_hash.to_string(),
    };
    if stripped.chars().count() <= LOG_URL_MAX_CHARS {
        return stripped;
    }
    let head: String = stripped.chars().take(LOG_URL_MAX_CHARS).collect();
    format!("{head}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 短签名 URL 也要去掉查询串，日志里不出现 auth_key 的值。
    #[test]
    fn truncate_for_log_strips_short_signed_query() {
        let url = "https://vdn3.vzuu.com/HD/6f1c2a3b-1111-2222-3333-444455556666.mp4?auth_key=1700000000-0-0-abcdef&expiration=1700003600";
        let logged = truncate_for_log(url);
        assert_eq!(
            logged,
            "https://vdn3.vzuu.com/HD/6f1c2a3b-1111-2222-3333-444455556666.mp4?…"
        );
        assert!(!logged.contains("auth_key"));
    }

    /// 没有查询串时只去掉 hash，原样保留路径。
    #[test]
    fn truncate_for_log_keeps_plain_url_and_drops_hash() {
        assert_eq!(
            truncate_for_log("https://a.com/v.mp4"),
            "https://a.com/v.mp4"
        );
        assert_eq!(
            truncate_for_log("https://a.com/v.mp4#t=3"),
            "https://a.com/v.mp4"
        );
    }

    /// 去掉查询串后仍过长时按字符数截断。
    #[test]
    fn truncate_for_log_truncates_long_path() {
        let url = format!("https://a.com/{}.mp4?sig=1", "p".repeat(400));
        let logged = truncate_for_log(&url);
        assert_eq!(logged.chars().count(), LOG_URL_MAX_CHARS + 1);
        assert!(logged.ends_with('…'));
        assert!(!logged.contains("sig="));
    }
}
