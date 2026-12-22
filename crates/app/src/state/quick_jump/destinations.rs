//! ⌘J 全作用域目录数据源：一次收集 Gallery 与 Clips 两个空间的文件夹和标签，
//! 每个目的地携带所属空间；主线程按资料库时间戳与请求号缓存，迟到回包一律丢弃。

use std::collections::HashSet;

use crate::api::{Backend, Folder, ScopeFilter};
use crate::state::navigation::AppSpace;

/// 带作用域的文件夹目的地。
#[derive(Clone, Debug)]
pub(crate) struct ScopeFolder {
    pub space: AppSpace,
    pub folder: Folder,
}

/// 带作用域的标签目的地。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScopeTag {
    pub space: AppSpace,
    pub name: String,
}

/// 全图库（两个空间）目的地的内存快照。
#[derive(Clone, Debug, Default)]
pub(crate) struct JumpDestinations {
    pub folders: Vec<ScopeFolder>,
    pub tags: Vec<ScopeTag>,
}

impl JumpDestinations {
    /// 后台缓存尚未就绪时的当前空间回退（与旧行为一致，仅保证当前空间可用）。
    pub(crate) fn live_only(space: AppSpace, folders: &[Folder], tags: &[String]) -> Self {
        Self {
            folders: folders
                .iter()
                .cloned()
                .map(|folder| ScopeFolder { space, folder })
                .collect(),
            tags: tags
                .iter()
                .filter(|name| !name.trim().is_empty())
                .map(|name| ScopeTag {
                    space,
                    name: name.clone(),
                })
                .collect(),
        }
    }
}

/// 从真实后端同时查询两个作用域的文件夹与标签；后台任务与测试共用同一实现。
pub(crate) fn collect_jump_destinations(
    backend: &dyn Backend,
) -> Result<JumpDestinations, String> {
    let mut folders = Vec::new();
    let mut seen_folders = HashSet::new();
    for scope in [ScopeFilter::Gallery, ScopeFilter::Clips] {
        let space = AppSpace::from_scope(scope);
        let scoped = backend
            .folders_for(Some(scope))
            .map_err(|error| error.to_string())?;
        for folder in scoped {
            // 真实核心库的文件夹 id 全局唯一；忽略作用域的后端（如演示库）回退到先查到的空间。
            if seen_folders.insert(folder.id.clone()) {
                folders.push(ScopeFolder { space, folder });
            }
        }
    }
    let mut tags = Vec::new();
    for scope in [ScopeFilter::Gallery, ScopeFilter::Clips] {
        let space = AppSpace::from_scope(scope);
        let scoped = backend
            .tags_for(Some(scope))
            .map_err(|error| error.to_string())?;
        tags.extend(
            scoped
                .into_iter()
                .filter(|tag| !tag.name.trim().is_empty())
                .map(|tag| ScopeTag {
                    space,
                    name: tag.name,
                }),
        );
    }
    Ok(JumpDestinations { folders, tags })
}

/// 主线程目的地缓存状态：绑定资料库时间戳与单调请求号，只接受最新请求的成功回包。
#[derive(Clone, Debug, Default)]
pub(crate) struct QuickJumpDestinationState {
    stamp: String,
    request_id: u64,
    data: Option<JumpDestinations>,
}

impl QuickJumpDestinationState {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// 发新请求：换库或首次请求清零旧缓存，返回本次请求号。
    pub(crate) fn next_request(&mut self, stamp: &str) -> u64 {
        if self.stamp != stamp {
            self.stamp = stamp.to_string();
            self.request_id = 0;
            self.data = None;
        }
        self.request_id = self.request_id.wrapping_add(1).max(1);
        self.request_id
    }

    /// 接受后台回包：仅当前资料库最新请求的成功结果会更新缓存。
    pub(crate) fn accept(
        &mut self,
        stamp: &str,
        request_id: u64,
        result: Result<JumpDestinations, String>,
    ) -> bool {
        if self.stamp != stamp || self.request_id != request_id {
            return false;
        }
        match result {
            Ok(data) => {
                self.data = Some(data);
                true
            }
            Err(_) => false,
        }
    }

    pub(crate) fn for_library(&self, stamp: &str) -> Option<&JumpDestinations> {
        if self.stamp == stamp {
            self.data.as_ref()
        } else {
            None
        }
    }
}
