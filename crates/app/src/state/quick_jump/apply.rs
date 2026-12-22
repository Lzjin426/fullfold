//! ⌘J 目的地 → 工作区视图的纯函数解析：只计算最终空间 / 导航 / 条件，
//! 不持有也不修改选中条目、历史撤销栈或任何图库数据。

use crate::api::Folder;
use crate::state::navigation::{AppSpace, Conditions, NavSel, resolve_nav_target};

use super::catalog::JumpTarget;

/// 跳转后的最终视图状态（与 AppView 字段一一对应）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct JumpResolution {
    pub space: AppSpace,
    pub nav: NavSel,
    pub conds: Conditions,
}

/// 解析跳转目标：
/// - 文件夹与外部仓库属于图像空间，从剪藏模式跳转会切换到图像空间并清空旧筛选；
/// - 标签作为独立筛选视图激活（清空旧条件后只保留该标签）；
/// - 核心视图沿用侧栏语义保留已有条件；
/// - 模式切换只改空间并清空旧筛选。
/// 目标在当前文件夹集合中失效时返回 `None`（目录已回收该目标时不会误跳）。
pub(crate) fn resolve_jump_view(
    target: &JumpTarget,
    current_space: AppSpace,
    current_conds: &Conditions,
    folders: &[Folder],
) -> Option<JumpResolution> {
    let mut conds = current_conds.clone();
    match target {
        JumpTarget::Inbox => Some(JumpResolution {
            space: current_space,
            nav: resolve_nav_target(NavSel::Inbox, &mut conds),
            conds,
        }),
        JumpTarget::All => Some(JumpResolution {
            space: current_space,
            nav: resolve_nav_target(NavSel::All, &mut conds),
            conds,
        }),
        JumpTarget::Archived => Some(JumpResolution {
            space: current_space,
            nav: resolve_nav_target(NavSel::Archived, &mut conds),
            conds,
        }),
        JumpTarget::Folder(id) => {
            if !folders.iter().any(|folder| &folder.id == id) {
                return None;
            }
            if current_space != AppSpace::Gallery {
                conds = Conditions::default();
            }
            let nav = resolve_nav_target(NavSel::Folder(id.clone()), &mut conds);
            Some(JumpResolution {
                space: AppSpace::Gallery,
                nav,
                conds,
            })
        }
        JumpTarget::Tag(name) => {
            if name.trim().is_empty() {
                return None;
            }
            let mut conds = Conditions::default();
            conds.tags.push(name.clone());
            Some(JumpResolution {
                space: current_space,
                nav: NavSel::All,
                conds,
            })
        }
        JumpTarget::Repo(id) => {
            if id.is_empty() {
                return None;
            }
            if current_space != AppSpace::Gallery {
                conds = Conditions::default();
            }
            Some(JumpResolution {
                space: AppSpace::Gallery,
                nav: NavSel::QuietRepo(id.clone()),
                conds,
            })
        }
        JumpTarget::Space(next) => Some(JumpResolution {
            space: *next,
            nav: NavSel::All,
            conds: if *next == current_space {
                current_conds.clone()
            } else {
                Conditions::default()
            },
        }),
    }
}
