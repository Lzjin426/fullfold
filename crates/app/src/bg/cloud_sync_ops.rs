//! 云同步后台运行时入口：把 `Job::CloudSync` 交给按代次隔离的调度器执行。

#![cfg(not(target_family = "wasm"))]

use std::sync::Arc;

use super::cloud_sync::{
    CloudContextFactory, CloudMsgSink, CloudScheduler, CloudSyncContext,
};
use super::cloud_sync_msgs::CloudSyncJob;
use super::{Job, MsgSink, Worker};

pub(super) struct CloudRuntime {
    scheduler: Option<CloudScheduler>,
}

impl CloudRuntime {
    pub(super) fn new() -> Self {
        Self { scheduler: None }
    }

    /// 把云同步任务转发到按库代次隔离的云同步线程；真实远端构造前不会联网。
    pub(super) fn forward(&mut self, sink: MsgSink, job: CloudSyncJob) {
        let scheduler = self.scheduler.get_or_insert_with(|| {
            let factory: CloudContextFactory = Arc::new(CloudSyncContext::production);
            let out = sink.clone();
            let msg_sink: CloudMsgSink = Arc::new(move |msg| {
                let _ = out.send(msg);
            });
            CloudScheduler::new(factory, msg_sink)
        });
        scheduler.submit(job);
    }
}

impl Worker {
    pub(super) fn run_cloud_sync(&mut self, job: Job) {
        if let Job::CloudSync(job) = job {
            let sink = self.tx.clone();
            self.cloud_runtime.forward(sink, job);
        }
    }
}
