//! ⌘J 目的地目录：只收录文件夹、标签、常用视图、外部仓库与模式切换，
//! 绝不混入具体图片或剪藏；目录在每次打开时由当前图库状态重建，名称变更实时同步。

use crate::api::Folder;
use crate::state::navigation::AppSpace;

use super::pinyin::{forms_for, score_forms, tokenize_query, TextForms};

/// 目的地类型（仅用于展示标签与排序，不参与数据写入）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JumpKind {
    View,
    Folder,
    Tag,
    Repo,
    Space,
}

/// 跳转目的地：稳定标识与导航目标一一对应，记录「最近去过」用键而非下标。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum JumpTarget {
    Inbox,
    All,
    Archived,
    Folder(String),
    Tag(String),
    Repo(String),
    Space(AppSpace),
}

impl JumpTarget {
    /// 持久化与最近去过使用的稳定键；文件夹按 id 记录，重命名后仍能命中新名称。
    pub(crate) fn record_key(&self) -> String {
        match self {
            JumpTarget::Inbox => "view:inbox".to_string(),
            JumpTarget::All => "view:all".to_string(),
            JumpTarget::Archived => "view:archived".to_string(),
            JumpTarget::Folder(id) => format!("folder:{id}"),
            JumpTarget::Tag(name) => format!("tag:{name}"),
            JumpTarget::Repo(id) => format!("repo:{id}"),
            JumpTarget::Space(space) => format!("space:{}", space.as_str()),
        }
    }
}

/// 外部仓库来源：由调用方提供已解析好的 id、展示名与检索别名（如 Quiet / Obsidian）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct JumpRepo {
    pub id: String,
    pub label: String,
    pub aliases: Vec<String>,
}

/// 目录构建输入：每次打开 ⌘J 时从当前图库内存状态快照构建，保证增删改即时可见。
pub(crate) struct JumpSources<'a> {
    pub folders: &'a [Folder],
    pub tags: &'a [String],
    pub repos: &'a [JumpRepo],
}

/// 目录条目：预计算全部匹配形态，单次按键过滤只做内存扫描。
#[derive(Clone, Debug)]
pub(crate) struct JumpEntry {
    pub target: JumpTarget,
    pub label: String,
    pub detail: String,
    pub kind: JumpKind,
    pub key: String,
    forms: Vec<(TextForms, i32)>,
    order: usize,
}

impl JumpEntry {
    fn new(
        target: JumpTarget,
        label: String,
        detail: String,
        kind: JumpKind,
        forms: Vec<(TextForms, i32)>,
        order: usize,
    ) -> Self {
        let key = target.record_key();
        Self {
            target,
            label,
            detail,
            kind,
            key,
            forms,
            order,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct JumpCatalog {
    entries: Vec<JumpEntry>,
}

const FOLDER_ANCESTOR_PENALTY: i32 = 150;
const ALIAS_PENALTY: i32 = 60;

fn forms_with_penalty(forms: Vec<(TextForms, i32)>, penalty: i32) -> Vec<(TextForms, i32)> {
    forms
        .into_iter()
        .map(|(form, base)| (form, base + penalty))
        .collect()
}

fn one_form(text: &str, penalty: i32) -> Vec<(TextForms, i32)> {
    vec![(forms_for(text), penalty)]
}

fn labels_forms(label: &str, aliases: &[&str], alias_penalty: i32) -> Vec<(TextForms, i32)> {
    let mut forms = one_form(label, 0);
    for alias in aliases {
        if alias.eq_ignore_ascii_case(label) {
            continue;
        }
        forms.extend(one_form(alias, alias_penalty));
    }
    forms
}

fn folder_ancestor_names(
    lookup: &std::collections::HashMap<&str, &Folder>,
    parent_id: Option<&str>,
) -> Vec<String> {
    let mut names = Vec::new();
    let mut current = parent_id;
    let mut visited = std::collections::HashSet::new();
    while let Some(id) = current {
        if !visited.insert(id) {
            break;
        }
        let Some(folder) = lookup.get(id) else {
            break;
        };
        names.push(folder.name.clone());
        current = folder.parent.as_deref();
    }
    names
}

impl JumpCatalog {
    /// 由当前图库状态构建目的地目录。
    pub(crate) fn build(sources: &JumpSources<'_>) -> Self {
        let mut entries = Vec::new();
        let mut order = 0usize;
        let mut next_order = || {
            let current = order;
            order += 1;
            current
        };

        // 常用核心视图：收件箱 / 全部 / 归档。
        for (target, label, aliases) in [
            (
                JumpTarget::Inbox,
                crate::i18n::t("收件箱"),
                &["inbox", "收件箱"][..],
            ),
            (JumpTarget::All, crate::i18n::t("全部"), &["all", "全部"][..]),
            (
                JumpTarget::Archived,
                crate::i18n::t("归档"),
                &["archive", "archived", "归档"][..],
            ),
        ] {
            entries.push(JumpEntry::new(
                target,
                label.to_string(),
                crate::i18n::t("视图").to_string(),
                JumpKind::View,
                labels_forms(label, aliases, ALIAS_PENALTY),
                next_order(),
            ));
        }

        // 文件夹：按完整路径展示并匹配（含多层路径与祖先名称）；路径只预计算一次。
        let lookup = crate::ui::shared::folder_lookup(sources.folders);
        let mut folder_paths: Vec<(String, &Folder)> = sources
            .folders
            .iter()
            .map(|folder| {
                let path = crate::ui::shared::path_from_lookup(&lookup, &folder.id);
                let display = if path.is_empty() {
                    folder.name.clone()
                } else {
                    path
                };
                (display, folder)
            })
            .collect();
        folder_paths.sort_by(|(left_path, left), (right_path, right)| {
            left_path
                .cmp(right_path)
                .then_with(|| left.id.cmp(&right.id))
        });
        for (display, folder) in folder_paths {
            let mut forms = one_form(&display, 0);
            if folder.name != display {
                forms.extend(one_form(&folder.name, 0));
            }
            for ancestor in folder_ancestor_names(&lookup, folder.parent.as_deref()) {
                forms.extend(one_form(&ancestor, FOLDER_ANCESTOR_PENALTY));
            }
            entries.push(JumpEntry::new(
                JumpTarget::Folder(folder.id.clone()),
                display,
                crate::i18n::t("文件夹").to_string(),
                JumpKind::Folder,
                forms,
                next_order(),
            ));
        }

        // 标签：去重保序。
        let mut seen_tags = std::collections::HashSet::new();
        let mut sorted_tags: Vec<&String> = sources
            .tags
            .iter()
            .filter(|tag| !tag.trim().is_empty() && seen_tags.insert((*tag).clone()))
            .collect();
        sorted_tags.sort_by(|left, right| left.cmp(right));
        for tag in sorted_tags {
            entries.push(JumpEntry::new(
                JumpTarget::Tag(tag.clone()),
                tag.clone(),
                crate::i18n::t("标签").to_string(),
                JumpKind::Tag,
                one_form(tag, 0),
                next_order(),
            ));
        }

        // 外部仓库：展示名 + 来源别名（Quiet / Obsidian / Eagle 等）。
        let mut seen_repos = std::collections::HashSet::new();
        for repo in sources.repos {
            if repo.label.trim().is_empty() || !seen_repos.insert(repo.id.clone()) {
                continue;
            }
            let mut forms = one_form(&repo.label, 0);
            for alias in &repo.aliases {
                if !alias.trim().is_empty() && !alias.eq_ignore_ascii_case(&repo.label) {
                    forms.extend(one_form(alias, ALIAS_PENALTY));
                }
            }
            entries.push(JumpEntry::new(
                JumpTarget::Repo(repo.id.clone()),
                repo.label.clone(),
                crate::i18n::t("外部仓库").to_string(),
                JumpKind::Repo,
                forms,
                next_order(),
            ));
        }

        // 图像 / 剪藏模式切换：可检索但不占空输入默认列表。
        for (target, label, aliases) in [
            (
                JumpTarget::Space(AppSpace::Gallery),
                crate::i18n::t("图像模式"),
                &[
                    "图像", "图像空间", "图片", "模式", "gallery", "image", "images",
                ][..],
            ),
            (
                JumpTarget::Space(AppSpace::Clips),
                crate::i18n::t("剪藏模式"),
                &["剪藏", "剪藏空间", "模式", "clip", "clips"][..],
            ),
        ] {
            entries.push(JumpEntry::new(
                target,
                label.to_string(),
                crate::i18n::t("模式").to_string(),
                JumpKind::Space,
                forms_with_penalty(labels_forms(label, aliases, ALIAS_PENALTY), 80),
                next_order(),
            ));
        }

        Self { entries }
    }

    #[cfg(test)]
    pub(crate) fn entries(&self) -> &[JumpEntry] {
        &self.entries
    }

    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.entries.iter().any(|entry| entry.key == key)
    }

    pub(crate) fn entry_by_key(&self, key: &str) -> Option<&JumpEntry> {
        self.entries.iter().find(|entry| entry.key == key)
    }

    pub(crate) fn search(&self, query: &str) -> Vec<&JumpEntry> {
        let tokens = tokenize_query(query);
        if tokens.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(&JumpEntry, i32)> = self
            .entries
            .iter()
            .filter_map(|entry| {
                score_forms(&entry.forms, &tokens).map(|score| (entry, score))
            })
            .collect();
        hits.sort_by(|(left, left_score), (right, right_score)| {
            right_score
                .cmp(left_score)
                .then_with(|| left.label.chars().count().cmp(&right.label.chars().count()))
                .then_with(|| left.order.cmp(&right.order))
        });
        hits.truncate(60);
        hits.into_iter().map(|(entry, _)| entry).collect()
    }

    pub(crate) fn core_view_entries(&self) -> impl Iterator<Item = &JumpEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.kind == JumpKind::View)
    }

    pub(crate) fn repo_entries(&self) -> impl Iterator<Item = &JumpEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.kind == JumpKind::Repo)
    }
}
