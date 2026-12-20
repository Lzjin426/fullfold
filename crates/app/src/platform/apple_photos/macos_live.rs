//! macOS Live Photo 只读能力：识别 `PHAssetMediaSubtypePhotoLive` 并按需导出伴生视频。
//!
//! 待 macOS 真机验证：`PHAssetResourceManager requestDataForAssetResource:` 的
//! 分块回调、请求取消与超时清理行为（Windows 上无法运行）。

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc::runtime::{Object, YES};
use objc::{class, msg_send, sel, sel_impl};
use objc2_foundation::NSError;

use super::macos::{RetainedObject, asset_from_id, nsstring_to_string};
use super::media_kind::{LIVE_PHOTO_VIDEO_RESOURCE_TYPES, is_live_photo_subtypes};
use super::{ThumbOutcome, export_error_is_cloud};

fn asset_is_live_photo(asset: *mut Object) -> bool {
    if asset.is_null() {
        return false;
    }
    let subtypes: usize = unsafe { msg_send![asset, mediaSubtypes] };
    is_live_photo_subtypes(subtypes)
}

/// 仅查询媒体子类型位，不导出、不联网。非 Live Photo / 查不到资产返回 false。
pub(super) fn is_live_photo(local_id: &str) -> bool {
    objc::rc::autoreleasepool(|| unsafe {
        let asset = asset_from_id(local_id);
        asset_is_live_photo(asset)
    })
}

unsafe fn resource_type(resource: *mut Object) -> isize {
    unsafe { msg_send![resource, type] }
}

unsafe fn paired_video_resource(resources: *mut Object) -> *mut Object {
    if resources.is_null() {
        return std::ptr::null_mut();
    }
    let count: usize = unsafe { msg_send![resources, count] };
    for &kind in LIVE_PHOTO_VIDEO_RESOURCE_TYPES {
        for index in 0..count {
            let resource: *mut Object = unsafe { msg_send![resources, objectAtIndex: index] };
            if !resource.is_null() && unsafe { resource_type(resource) } == kind {
                return resource;
            }
        }
    }
    std::ptr::null_mut()
}

/// 异步请求期间由完成回调持有 PhotoKit 资源/选项，避免 autoreleasepool drain 后悬垂。
#[derive(Default)]
struct RequestResources {
    _resource: Option<RetainedObject>,
    _options: Option<RetainedObject>,
}

// SAFETY: RetainedObject 只保存 PhotoKit 对象的 +1 引用，release 线程安全；
// 这里仅用于把所有权随完成回调延后到请求结束。
unsafe impl Send for RequestResources {}

struct ExportSink {
    file: Option<File>,
    temp: PathBuf,
    dest: PathBuf,
    finished: bool,
    write_failed: bool,
}

impl ExportSink {
    /// 主线程取消/超时或回调收尾时关闭句柄并删除半成品。
    fn close_and_cleanup(&mut self, remove_dest: bool) {
        if let Some(file) = self.file.take() {
            drop(file);
        }
        let _ = std::fs::remove_file(&self.temp);
        if remove_dest {
            let _ = std::fs::remove_file(&self.dest);
        }
    }
}

/// 取消在途 data request（PhotoKit 回调可能随后仍到达，由共享 sink 状态忽略）。
fn cancel_data_request(request_id: isize) {
    if request_id <= 0 {
        return;
    }
    objc::rc::autoreleasepool(|| unsafe {
        let manager: *mut Object = msg_send![class!(PHAssetResourceManager), defaultManager];
        if !manager.is_null() {
            let _: () = msg_send![manager, cancelDataRequest: request_id];
        }
    });
}

fn error_outcome(error: *mut NSError) -> ThumbOutcome {
    // SAFETY: 完成回调返回的 NSError 对象在回调栈上有效，仅在当前作用域读取属性。
    let (domain, code, detail) = unsafe {
        let err_obj = error as *mut Object;
        let domain_obj: *mut Object = msg_send![err_obj, domain];
        let code: isize = msg_send![err_obj, code];
        let detail_obj: *mut Object = msg_send![err_obj, localizedDescription];
        (
            nsstring_to_string(domain_obj),
            code as i64,
            nsstring_to_string(detail_obj),
        )
    };
    if export_error_is_cloud(&domain, code) {
        ThumbOutcome::CloudOnly
    } else {
        let detail = if detail.trim().is_empty() {
            format!("{domain} ({code})")
        } else {
            detail
        };
        ThumbOutcome::Failed(crate::i18n::tf("原件导出失败：{}", &[("0", detail)]))
    }
}

/// 把 Live Photo 伴生视频原件导出到 `dest`（允许联网下载 iCloud 资源）。
///
/// 通过分块数据回调写入同目录临时文件，完成后再原子改名到 `dest`；取消或超时
/// 会显式 `cancelDataRequest:`、关闭并清理临时文件，完成回调通过共享状态忽略迟到事件。
pub(super) fn export_live_photo_video(
    local_id: &str,
    dest: &Path,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    if cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Relaxed))
    {
        let _ = std::fs::remove_file(dest);
        return ThumbOutcome::Canceled;
    }
    let _ = std::fs::remove_file(dest);
    if let Some(parent) = dest.parent() {
        if let Err(err) = std::fs::create_dir_all(parent) {
            return ThumbOutcome::Failed(crate::i18n::tf(
                "创建原件导出目录失败：{}",
                &[("0", err.to_string())],
            ));
        }
    }
    let file_name = dest
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "live-photo.mov".to_string());
    let temp = dest.with_file_name(format!("{file_name}.{}.part", std::process::id()));
    let _ = std::fs::remove_file(&temp);
    let file = match OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&temp)
    {
        Ok(file) => file,
        Err(err) => {
            return ThumbOutcome::Failed(crate::i18n::tf(
                "原件导出失败：{}",
                &[("0", err.to_string())],
            ))
        }
    };
    let sink = Arc::new(Mutex::new(ExportSink {
        file: Some(file),
        temp: temp.clone(),
        dest: dest.to_path_buf(),
        finished: false,
        write_failed: false,
    }));
    let resources = Arc::new(Mutex::new(RequestResources::default()));
    let (tx, rx) = mpsc::channel();

    let sink_for_data = sink.clone();
    let data_block = RcBlock::new(move |data: *mut Object| {
        if data.is_null() {
            return;
        }
        let Ok(mut sink) = sink_for_data.lock() else {
            return;
        };
        if sink.finished || sink.write_failed {
            return;
        }
        let Some(file) = sink.file.as_mut() else {
            return;
        };
        // SAFETY: NSData 指针仅在本次回调调用栈内有效；立即同步写入，不保留引用。
        let bytes: &[u8] = unsafe {
            let len: usize = msg_send![data, length];
            let ptr: *const u8 = msg_send![data, bytes];
            if ptr.is_null() || len == 0 {
                &[]
            } else {
                std::slice::from_raw_parts(ptr, len)
            }
        };
        if file.write_all(bytes).is_err() {
            sink.write_failed = true;
        }
    });

    let sink_for_done = sink.clone();
    let resources_for_done = resources.clone();
    let cancel_for_block = cancel.clone();
    let _data_alive = data_block.clone();
    let completion_block = RcBlock::new(move |error: *mut NSError| {
        // 让数据回调块与 PhotoKit 资源/选项至少存活到完成回调返回。
        let _keep_data = &_data_alive;
        let _keep_resources = &resources_for_done;
        let canceled = cancel_for_block
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed));
        let outgoing = {
            let Ok(mut sink) = sink_for_done.lock() else {
                return;
            };
            if sink.finished {
                return;
            }
            sink.finished = true;
            if let Some(file) = sink.file.take() {
                drop(file);
            }
            if canceled {
                sink.close_and_cleanup(true);
                Some(ThumbOutcome::Canceled)
            } else if !error.is_null() {
                sink.close_and_cleanup(false);
                Some(error_outcome(error))
            } else if sink.write_failed {
                sink.close_and_cleanup(false);
                Some(ThumbOutcome::Failed(
                    crate::i18n::t("原件写入失败").to_string(),
                ))
            } else if std::fs::rename(&sink.temp, &sink.dest).is_ok() {
                Some(ThumbOutcome::Ready(Vec::new()))
            } else {
                sink.close_and_cleanup(false);
                Some(ThumbOutcome::Failed(
                    crate::i18n::t("原件写入失败").to_string(),
                ))
            }
        };
        if let Some(outcome) = outgoing {
            let _ = tx.send(outcome);
        }
    });

    let request_id: isize = objc::rc::autoreleasepool(|| unsafe {
        let asset = asset_from_id(local_id);
        if asset.is_null() || !asset_is_live_photo(asset) {
            return 0;
        }
        let resources_ptr: *mut Object =
            msg_send![class!(PHAssetResource), assetResourcesForAsset: asset];
        let resource = paired_video_resource(resources_ptr);
        if resource.is_null() {
            return 0;
        }
        let manager: *mut Object = msg_send![class!(PHAssetResourceManager), defaultManager];
        if manager.is_null() {
            return 0;
        }
        // 异步请求期间显式持有资源与选项对象；所有权交给完成回调闭包里的 Arc。
        let _: () = msg_send![resource, retain];
        let opts: *mut Object = msg_send![class!(PHAssetResourceRequestOptions), new];
        if opts.is_null() {
            let _: () = msg_send![resource, release];
            return 0;
        }
        let _: () = msg_send![opts, setNetworkAccessAllowed: YES];
        if let Ok(mut keep) = resources.lock() {
            keep._resource = Some(RetainedObject(resource));
            keep._options = Some(RetainedObject(opts));
        } else {
            let _: () = msg_send![opts, release];
            let _: () = msg_send![resource, release];
            return 0;
        }
        let data_ptr = RcBlock::as_ptr(&data_block) as *mut Object;
        let completion_ptr = RcBlock::as_ptr(&completion_block) as *mut Object;
        msg_send![manager,
            requestDataForAssetResource: resource
            options: opts
            dataReceivedHandler: data_ptr
            completionHandler: completion_ptr
        ]
    });
    if request_id <= 0 {
        if let Ok(mut keep) = resources.lock() {
            keep._resource = None;
            keep._options = None;
        }
        if let Ok(mut sink) = sink.lock() {
            sink.finished = true;
            sink.close_and_cleanup(true);
        }
        return ThumbOutcome::Failed(crate::i18n::t("无法请求照片原件").to_string());
    }

    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            cancel_data_request(request_id);
            if let Ok(mut sink) = sink.lock() {
                sink.finished = true;
                sink.close_and_cleanup(true);
            }
            return ThumbOutcome::Canceled;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            cancel_data_request(request_id);
            if let Ok(mut sink) = sink.lock() {
                sink.finished = true;
                sink.close_and_cleanup(true);
            }
            return ThumbOutcome::Failed(crate::i18n::t("等待照片原件超时").to_string());
        }
        let wait = remaining.min(Duration::from_millis(40));
        match rx.recv_timeout(wait) {
            Ok(ThumbOutcome::Ready(_)) if dest.is_file() => return ThumbOutcome::Ready(Vec::new()),
            Ok(ThumbOutcome::Ready(_)) => {
                return ThumbOutcome::Failed(crate::i18n::t("原件写入失败").to_string())
            }
            Ok(other) => return other,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                cancel_data_request(request_id);
                if let Ok(mut sink) = sink.lock() {
                    sink.finished = true;
                    sink.close_and_cleanup(true);
                }
                return ThumbOutcome::Failed(
                    crate::i18n::t("原件写入回调异常").to_string(),
                );
            }
        }
    }
}
