//! 非空库安全合并（M1）入口：保留本机原库，新建合并图库；先以干净空库只读加入并下载
//! 云端 A（v2 协议不变），再在本地预览/导入本机 B 内容。下载与本地准备期间不写云端，
//! 本机原库只读不动；导入完成后仍等待用户第二次选择同步方式才走普通 v2 批次上传。
//!
//! 实现拆分为：`merge_common`（计划/路径/清理）、`merge_snapshot`（只读快照/指纹）、
//! `merge_plan`（合并规则与预算）、`merge_stage`（预览/回滚/丢弃）、
//! `merge_apply`（本地导入/ready）与 `merge_upload`（上传前同 ID 碰撞守卫）。

pub use crate::sync::merge_stage::discard_merge_staging;

pub(crate) use crate::sync::merge_apply::merge_apply;
pub(crate) use crate::sync::merge_stage::merge_preview;
pub(crate) use crate::sync::merge_upload::{
    guard_merge_upload_collisions, merge_upload_active,
};
