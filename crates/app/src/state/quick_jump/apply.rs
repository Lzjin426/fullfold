//! ⌘J 目的地 → 工作区视图的纯函数解析：只计算最终空间 / 导航 / 条件，
//! 不持有也不修改选中条目、历史撤销栈或任何图库数据。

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
/// - 文件夹与标签落地到目的地自身所属空间（跨空间时清空旧筛选），不依赖当前空间目录校验；
/// - 外部仓库固定属于图像空间，跨空间时清空旧筛选；
/// - 核心视图沿用侧栏语义保留已有条件；
/// - 模式切换只改空间并清空旧筛选。
pub(crate) fn resolve_jump_view(
    target: &JumpTarget,
    current_space: AppSpace,
    current_conds: &Conditions,
) -> Option<JumpResolution> {
    match target {
        JumpTarget::Inbox => Some(JumpResolution {
            space: current_space,
            nav: NavSel::Inbox,
            conds: current_conds.clone(),
        }),
        JumpTarget::All => Some(JumpResolution {
            space: current_space,
            nav: NavSel::All,
            conds: current_conds.clone(),
        }),
        JumpTarget::Archived => Some(JumpResolution {
            space: current_space,
            nav: NavSel::Archived,
            conds: current_conds.clone(),
        }),
        JumpTarget::Folder { id, space } => {
            if id.trim().is_empty() {
                return None;
            }
            let mut conds = if *space == current_space {
                current_conds.clone()
            } else {
                Conditions::default()
            };
            let nav = resolve_nav_target(NavSel::Folder(id.clone()), &mut conds);
            Some(JumpResolution {
                space: *space,
                nav,
                conds,
            })
        }
        JumpTarget::Tag { name, space } => {
            if name.trim().is_empty() {
                return None;
            }
            let mut conds = Conditions::default();
            conds.tags.push(name.clone());
            Some(JumpResolution {
                space: *space,
                nav: NavSel::All,
                conds,
            })
        }
        JumpTarget::Repo(id) => {
            if id.trim().is_empty() {
                return None;
            }
            let conds = if current_space == AppSpace::Gallery {
                current_conds.clone()
            } else {
                Conditions::default()
            };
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

/// 工作区跳转落地的共享生产状态机：AppView 与回归测试通过同一入口推进
/// 空间 / 导航 / 条件，避免测试自写替代实现或各分支语义漂移。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct JumpWorkspaceState {
    pub space: AppSpace,
    pub nav: NavSel,
    pub conds: Conditions,
}

impl JumpWorkspaceState {
    pub(crate) fn new(space: AppSpace, nav: NavSel, conds: Conditions) -> Self {
        Self { space, nav, conds }
    }

    /// 解析并落地一个目的地；目标无效时返回 `None` 且不改状态。
    pub(crate) fn apply(&mut self, target: &JumpTarget) -> Option<JumpResolution> {
        let resolution = resolve_jump_view(target, self.space, &self.conds)?;
        self.space = resolution.space;
        self.nav = resolution.nav.clone();
        self.conds = resolution.conds.clone();
        Some(resolution)
    }
}
