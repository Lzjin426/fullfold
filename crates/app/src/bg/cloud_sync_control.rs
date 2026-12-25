//! 自部署控制类轻任务（健康检查/配对/初始化/生成配对码/揭示密钥）独立线程执行。
//!
//! 这些任务不排在长同步的串行 lane 之后：慢网/挂起同步时，「显示」「复制」「生成配对码」
//! 仍能立刻回包；取消标记置位后丢弃回包，界面代次过滤继续兜底。

#![cfg(not(target_family = "wasm"))]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::cloud_sync::{self, CloudContextFactory, CloudMsgSink};
use super::cloud_sync_msgs::CloudSyncJob;
use super::Msg;

fn is_cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::SeqCst)
}

/// 在独立短线程执行一条控制类任务；不阻塞也不被普通同步 lane 阻塞。
pub(super) fn spawn(
    factory: CloudContextFactory,
    sink: CloudMsgSink,
    cancel: Arc<AtomicBool>,
    job: CloudSyncJob,
    generation: u64,
) {
    let thread_cancel = cancel.clone();
    let _ = std::thread::Builder::new()
        .name(format!("fullfold-cloud-control-{generation}"))
        .spawn(move || {
            if is_cancelled(&thread_cancel) {
                return;
            }
            let target = job.target().clone();
            let ctx = match factory(target.clone()) {
                Ok(ctx) => ctx.with_cancel(thread_cancel.clone()),
                Err(message) => {
                    if let Some(msg) =
                        cloud_sync::selfhost_unavailable_msg(&job, target.library_gen, message)
                        && !is_cancelled(&thread_cancel)
                    {
                        (sink)(Msg::CloudSync(msg));
                    }
                    return;
                }
            };
            if let Some(msg) = cloud_sync::execute_selfhost_job(&ctx, &job)
                && !is_cancelled(&thread_cancel)
            {
                (sink)(Msg::CloudSync(msg));
            }
        });
}
