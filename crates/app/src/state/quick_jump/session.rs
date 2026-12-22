//! ⌘J 浮层的纯状态机：空输入展示「最近去过 + 常用视图 + 外部仓库」，
//! 输入后按拼音/原文匹配排序；方向键选择，回车只产出一个目的地，不携带任何写操作。

use super::catalog::{JumpCatalog, JumpEntry, JumpKind, JumpTarget};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JumpSectionKind {
    Recent,
    Core,
    Repos,
    Results,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct JumpRow {
    pub target: JumpTarget,
    pub label: String,
    pub detail: String,
    pub kind: JumpKind,
    pub key: String,
}

impl JumpRow {
    fn from_entry(entry: &JumpEntry) -> Self {
        Self {
            target: entry.target.clone(),
            label: entry.label.clone(),
            detail: entry.detail.clone(),
            kind: entry.kind,
            key: entry.key.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct JumpSection {
    pub kind: JumpSectionKind,
    pub title: String,
    pub rows: Vec<JumpRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuickJumpView {
    pub query: String,
    pub selected: usize,
    pub sections: Vec<JumpSection>,
    /// 扁平化行序（与 sections 顺序一致），方向键下标落在其中。
    pub rows: Vec<JumpRow>,
}

impl QuickJumpView {
    fn empty(query: &str) -> Self {
        Self {
            query: query.to_string(),
            selected: 0,
            sections: Vec::new(),
            rows: Vec::new(),
        }
    }
}

fn default_sections(catalog: &JumpCatalog, recent_keys: &[String]) -> Vec<JumpSection> {
    let mut sections = Vec::new();
    let mut recent_rows = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for key in recent_keys {
        if recent_rows.len() >= super::recents::QUICK_JUMP_RECENTS_MAX {
            break;
        }
        if !seen.insert(key.as_str()) {
            continue;
        }
        if let Some(entry) = catalog.entry_by_key(key) {
            recent_rows.push(JumpRow::from_entry(entry));
        }
    }
    if !recent_rows.is_empty() {
        sections.push(JumpSection {
            kind: JumpSectionKind::Recent,
            title: crate::i18n::t("最近去过").to_string(),
            rows: recent_rows,
        });
    }
    let core_rows: Vec<JumpRow> = catalog
        .core_view_entries()
        .map(JumpRow::from_entry)
        .collect();
    if !core_rows.is_empty() {
        sections.push(JumpSection {
            kind: JumpSectionKind::Core,
            title: crate::i18n::t("常用视图").to_string(),
            rows: core_rows,
        });
    }
    let repo_rows: Vec<JumpRow> = catalog.repo_entries().map(JumpRow::from_entry).collect();
    if !repo_rows.is_empty() {
        sections.push(JumpSection {
            kind: JumpSectionKind::Repos,
            title: crate::i18n::t("外部仓库").to_string(),
            rows: repo_rows,
        });
    }
    sections
}

fn result_section(catalog: &JumpCatalog, query: &str) -> Option<JumpSection> {
    let rows: Vec<JumpRow> = catalog
        .search(query)
        .into_iter()
        .map(JumpRow::from_entry)
        .collect();
    (!rows.is_empty()).then(|| JumpSection {
        kind: JumpSectionKind::Results,
        title: String::new(),
        rows,
    })
}

/// ⌘J 浮层控制器：每次查询变化重建有界行列表（最多 60 条命中，空输入为最近+核心视图）。
#[derive(Clone, Debug)]
pub(crate) struct QuickJumpController {
    catalog: JumpCatalog,
    recent_keys: Vec<String>,
    query: String,
    selected: usize,
    view: QuickJumpView,
}

impl QuickJumpController {
    pub(crate) fn new(catalog: JumpCatalog, recent_keys: Vec<String>) -> Self {
        let mut controller = Self {
            catalog,
            recent_keys,
            query: String::new(),
            selected: 0,
            view: QuickJumpView::empty(""),
        };
        controller.rebuild();
        controller
    }

    pub(crate) fn set_query(&mut self, query: &str) -> bool {
        if query == self.query {
            return false;
        }
        self.query = query.to_string();
        self.selected = 0;
        self.rebuild();
        true
    }

    fn rebuild(&mut self) {
        let sections = if super::pinyin::tokenize_query(&self.query).is_empty() {
            default_sections(&self.catalog, &self.recent_keys)
        } else {
            result_section(&self.catalog, &self.query)
                .into_iter()
                .collect::<Vec<_>>()
        };
        let rows: Vec<JumpRow> = sections
            .iter()
            .flat_map(|section| section.rows.iter().cloned())
            .collect();
        if rows.is_empty() {
            self.selected = 0;
        } else {
            self.selected = self.selected.min(rows.len() - 1);
        }
        self.view = QuickJumpView {
            query: self.query.clone(),
            selected: self.selected,
            sections,
            rows,
        };
    }

    pub(crate) fn view(&self) -> &QuickJumpView {
        &self.view
    }

    pub(crate) fn move_selection(&mut self, delta: i32) {
        let len = self.view.rows.len();
        if len == 0 {
            self.selected = 0;
            self.view.selected = 0;
            return;
        }
        let current = self.selected.min(len - 1) as i32;
        let next = (current + delta).clamp(0, len as i32 - 1) as usize;
        self.selected = next;
        self.view.selected = next;
    }

    pub(crate) fn selected_target(&self) -> Option<&JumpTarget> {
        self.view
            .rows
            .get(self.selected)
            .map(|row| &row.target)
    }

    /// 回车确认：只返回选中的目的地，不修改任何图库数据。
    pub(crate) fn confirm(&self) -> Option<JumpTarget> {
        self.selected_target().cloned()
    }

    pub(crate) fn row_offset_y(&self, row_index: usize) -> f32 {
        let mut y = 0.0;
        let mut remaining = row_index;
        for section in &self.view.sections {
            if !section.title.is_empty() {
                y += QUICK_JUMP_SECTION_H;
            }
            if remaining < section.rows.len() {
                return y + remaining as f32 * QUICK_JUMP_ROW_H;
            }
            remaining = remaining.saturating_sub(section.rows.len());
            y += section.rows.len() as f32 * QUICK_JUMP_ROW_H;
        }
        y
    }
}

/// 供 UI 渲染与滚动共用的行高常量（与 `row_offset_y` 同步）。
pub(crate) const QUICK_JUMP_ROW_H: f32 = 40.0;
pub(crate) const QUICK_JUMP_SECTION_H: f32 = 28.0;
