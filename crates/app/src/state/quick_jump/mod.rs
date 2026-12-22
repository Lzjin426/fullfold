//! ⌘J 全局快捷跳转核心（纯本地、零网络、零写操作）：
//! 目的地目录 + 拼音匹配 + 最近去过（按图库隔离持久化）+ 视图解析。

mod apply;
mod catalog;
mod destinations;
mod pinyin;
mod recents;
mod session;

pub(crate) use apply::{JumpResolution, JumpWorkspaceState, resolve_jump_view};
pub(crate) use catalog::{JumpCatalog, JumpKind, JumpRepo, JumpSources, JumpTarget};
pub(crate) use destinations::{
    JumpDestinations, QuickJumpDestinationState, ScopeFolder, ScopeTag,
    collect_jump_destinations,
};
pub(crate) use recents::{QuickJumpRecents, load_persisted};
#[allow(unused_imports)]
pub(crate) use session::{
    JumpSectionKind, QUICK_JUMP_ROW_H, QUICK_JUMP_SECTION_H, QuickJumpController,
};
