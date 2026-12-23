//! 图库素材星级评分：仅右栏单选/多选可见，点击同一星清除，混合值显示「评分不一」。
//!
//! 评分写入按「库代次 + 请求序号 + 逐项最新序号」校验回包：失败项优先回读真实值，
//! 回读也失败时回到该项最后已确认评分并标记「不确定」，绝不回到未落盘的乐观值；
//! 迟到的旧响应不得覆盖新评分，切库后旧库响应按库代次丢弃；不确定项可由用户刷新。

use std::collections::{HashMap, HashSet};

use crate::api::RatingPatchOutcome;
use crate::*;

/// 由所选图片的星级计算右栏展示状态：`(统一值, 是否混合)`；空集合返回 None。
pub(crate) fn rating_from_values(values: &[u8]) -> Option<(u8, bool)> {
    let first = *values.first()? as u8;
    let first = first.min(5);
    let mixed = values.iter().any(|value| (*value).min(5) != first);
    Some((first, mixed))
}

/// 点击第 `star` 颗星后的目标评分：同星再点清除（0），混合态点击统一设为该星。
pub(crate) fn rating_click_value(current: u8, mixed: bool, star: u8) -> u8 {
    let star = star.clamp(1, 5);
    if !mixed && current.min(5) == star {
        0
    } else {
        star
    }
}

/// 一次评分保存请求的上下文（`before` 仅用于首次没有确认记录时作为确认种子）。
#[derive(Clone, Debug)]
pub(crate) struct RatingRequest {
    pub library_generation: u64,
    pub ids: Vec<ItemId>,
    pub target: u8,
    pub before: HashMap<ItemId, u8>,
}

/// 应用级评分流程状态：记录每项最新请求序号、在飞请求、最后已确认评分与不确定状态。
#[derive(Default)]
pub(crate) struct RatingFlowState {
    /// 当前打开的库代次；切库后旧库回包一律丢弃。
    pub library_generation: u64,
    next_request: u64,
    latest_by_item: HashMap<ItemId, u64>,
    requests: HashMap<u64, RatingRequest>,
    /// 每项最后已确认（成功落盘或回读成功）的评分。
    confirmed: HashMap<ItemId, u8>,
    /// 写入与回读均失败、当前真实评分未知的条目。
    uncertain: HashSet<ItemId>,
    refresh_seq: u64,
    /// 条目 → 最近一次读取刷新请求序号（旧刷新回包不得覆盖新值）。
    refresh_by_item: HashMap<ItemId, u64>,
}

impl RatingFlowState {
    /// 切换资料库：作废所有旧库请求与项序号，防止串项或迟到响应覆盖新库。
    pub(crate) fn reset_for_library(&mut self, library_generation: u64) {
        *self = Self {
            library_generation,
            ..Default::default()
        };
    }

    /// 登记一次评分请求，并把涉及条目指向该请求；返回全局请求序号。
    pub(crate) fn begin(
        &mut self,
        ids: &[ItemId],
        target: u8,
        before: HashMap<ItemId, u8>,
    ) -> u64 {
        self.next_request = self.next_request.wrapping_add(1).max(1);
        let request_id = self.next_request;
        for id in ids {
            // 首次请求前界面值就是已知真实值，先作为确认种子；已有在飞请求时不能把乐观值当确认。
            if !self.latest_by_item.contains_key(id) && !self.confirmed.contains_key(id) {
                if let Some(old) = before.get(id) {
                    self.confirmed.insert(id.clone(), *old);
                }
            }
            self.latest_by_item.insert(id.clone(), request_id);
        }
        self.requests.insert(
            request_id,
            RatingRequest {
                library_generation: self.library_generation,
                ids: ids.to_vec(),
                target,
                before,
            },
        );
        request_id
    }

    /// 条目当前是否有在飞评分（避免无关补丁用旧值覆盖乐观评分）。
    pub(crate) fn is_pending(&self, id: &ItemId) -> bool {
        self.latest_by_item.contains_key(id)
    }

    pub(crate) fn confirmed_map(&self) -> &HashMap<ItemId, u8> {
        &self.confirmed
    }

    pub(crate) fn confirmed_rating(&self, id: &ItemId) -> Option<u8> {
        self.confirmed.get(id).copied()
    }

    pub(crate) fn is_uncertain(&self, id: &ItemId) -> bool {
        self.uncertain.contains(id)
    }

    pub(crate) fn set_confirmed(&mut self, id: &ItemId, rating: u8) {
        self.confirmed.insert(id.clone(), rating);
        self.uncertain.remove(id);
    }

    pub(crate) fn set_uncertain(&mut self, id: &ItemId, uncertain: bool) {
        if uncertain {
            self.uncertain.insert(id.clone());
        } else {
            self.uncertain.remove(id);
        }
    }

    /// 登记一次读取刷新请求；返回全局刷新序号。只读，不写库。
    pub(crate) fn begin_refresh(&mut self, ids: &[ItemId]) -> u64 {
        self.refresh_seq = self.refresh_seq.wrapping_add(1).max(1);
        let request_id = self.refresh_seq;
        for id in ids {
            self.refresh_by_item.insert(id.clone(), request_id);
        }
        request_id
    }

    pub(crate) fn is_refreshing(&self, id: &ItemId) -> bool {
        self.refresh_by_item.contains_key(id)
    }

    /// 接收刷新回包：库代次/请求不匹配或已被新刷新覆盖时返回 None。
    pub(crate) fn take_refresh(
        &mut self,
        library_generation: u64,
        request_id: u64,
    ) -> Option<Vec<ItemId>> {
        if library_generation != self.library_generation {
            return None;
        }
        let mut ids: Vec<ItemId> = self
            .refresh_by_item
            .iter()
            .filter(|(_, seq)| **seq == request_id)
            .map(|(id, _)| id.clone())
            .collect();
        if ids.is_empty() {
            return None;
        }
        ids.sort();
        for id in &ids {
            self.refresh_by_item.remove(id);
        }
        Some(ids)
    }

    /// 应用单项刷新结果；在飞保存优先，返回应回写界面的真实评分。
    pub(crate) fn apply_refresh_value(
        &mut self,
        id: &ItemId,
        rating: Option<u8>,
    ) -> Option<u8> {
        if self.latest_by_item.contains_key(id) {
            return None;
        }
        match rating {
            Some(rating) => {
                self.set_confirmed(id, rating);
                Some(rating)
            }
            None => {
                self.set_uncertain(id, true);
                None
            }
        }
    }

    /// 接收回包：库代次不匹配或请求未知时返回 None；返回请求与仍由它负责的条目。
    ///
    /// 已被更新请求覆盖的条目不再属于本次响应，旧响应不能改写它们。
    pub(crate) fn take_response(
        &mut self,
        library_generation: u64,
        request_id: u64,
    ) -> Option<(RatingRequest, Vec<ItemId>)> {
        if library_generation != self.library_generation {
            return None;
        }
        let request = self.requests.get(&request_id)?;
        if request.library_generation != library_generation {
            return None;
        }
        let request = self.requests.remove(&request_id)?;
        let mut latest = Vec::new();
        for id in &request.ids {
            if self.latest_by_item.get(id) == Some(&request_id) {
                latest.push(id.clone());
                self.latest_by_item.remove(id);
            }
        }
        Some((request, latest))
    }
}

/// 回包对账结果：界面回写值、逐项确认/不确定更新与成功/失败数。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RatingReconcile {
    pub updates: Vec<(ItemId, u8)>,
    pub confirmed_updates: Vec<(ItemId, u8)>,
    pub uncertain_updates: Vec<(ItemId, bool)>,
    pub saved: usize,
    pub failed: usize,
    pub first_error: Option<String>,
}

/// 把核心逐项结果对账成界面回写值；失败项优先回读真实值，回读不到保持最后已确认评分
/// 并标记不确定（绝不回退到未落盘的乐观中间值）；被新请求覆盖的旧响应仍更新确认知识。
pub(crate) fn reconcile_rating_results(
    request: &RatingRequest,
    latest_ids: &[ItemId],
    result: &std::result::Result<Vec<RatingPatchOutcome>, String>,
    confirmed: &HashMap<ItemId, u8>,
) -> RatingReconcile {
    let mut out = RatingReconcile {
        updates: Vec::new(),
        confirmed_updates: Vec::new(),
        uncertain_updates: Vec::new(),
        saved: 0,
        failed: 0,
        first_error: None,
    };
    let latest: HashSet<&str> = latest_ids.iter().map(String::as_str).collect();
    let fallback = |id: &ItemId| confirmed.get(id).copied().unwrap_or(0);
    let mut fail_latest = |out: &mut RatingReconcile, id: &ItemId, message: String| {
        out.failed += 1;
        if out.first_error.is_none() {
            out.first_error = Some(message);
        }
        out.updates.push((id.clone(), fallback(id)));
    };
    let mut fail_unknown = |out: &mut RatingReconcile, id: &ItemId| {
        out.uncertain_updates.push((id.clone(), true));
    };
    match result {
        Err(error) => {
            let message = crate::error_copy::humanize(error);
            for id in &request.ids {
                fail_unknown(&mut out, id);
                if latest.contains(id.as_str()) {
                    fail_latest(&mut out, id, message.clone());
                }
            }
        }
        Ok(outcomes) => {
            let mut by_id: HashMap<&str, &RatingPatchOutcome> = HashMap::new();
            for outcome in outcomes {
                by_id.insert(outcome.id.as_str(), outcome);
            }
            for id in &request.ids {
                let is_latest = latest.contains(id.as_str());
                match by_id.remove(id.as_str()) {
                    Some(outcome) if outcome.error.is_none() => {
                        let rating = outcome
                            .item
                            .as_ref()
                            .map(|item| item.rating)
                            .unwrap_or(request.target);
                        out.confirmed_updates.push((id.clone(), rating));
                        out.uncertain_updates.push((id.clone(), false));
                        if is_latest {
                            out.updates.push((id.clone(), rating));
                            out.saved += 1;
                        }
                    }
                    Some(outcome) => {
                        if let Some(item) = &outcome.item {
                            out.confirmed_updates.push((id.clone(), item.rating));
                            out.uncertain_updates.push((id.clone(), false));
                            if is_latest {
                                out.updates.push((id.clone(), item.rating));
                            }
                        } else {
                            fail_unknown(&mut out, id);
                            if is_latest {
                                out.updates.push((id.clone(), fallback(id)));
                            }
                        }
                        if is_latest {
                            out.failed += 1;
                            if out.first_error.is_none() {
                                let message = outcome.error.as_deref().unwrap_or("");
                                out.first_error =
                                    Some(crate::error_copy::humanize(message));
                            }
                        }
                    }
                    None => {
                        fail_unknown(&mut out, id);
                        if is_latest {
                            fail_latest(
                                &mut out,
                                id,
                                crate::i18n::t("未收到评分保存结果").to_string(),
                            );
                        }
                    }
                }
            }
        }
    }
    out
}

impl AppView {
    /// 当前评分选择：返回 `(全部同值评分 0..=5, 是否混合)`；无可评分条目返回 None。
    pub(crate) fn rating_selection(&self) -> Option<(u8, bool)> {
        if self.space != AppSpace::Gallery
            || self.quiet_gallery_active()
            || self.navigation.nav == NavSel::Trash
            || self.clip_images.active
            || self.collection.selection.is_empty()
            || crate::state::external_search::selection_has_external_ids(&self.collection.selection)
        {
            return None;
        }
        if self.collection.selection.len() == 1 {
            let (_, item, _) = self.collection.sel_item.as_ref()?;
            if item.kind != ItemKind::Image {
                return None;
            }
            return rating_from_values(&[item.rating]);
        }
        if self.collection.sel_items.is_empty() {
            return None;
        }
        if self
            .collection
            .sel_items
            .iter()
            .any(|item| item.kind != ItemKind::Image)
        {
            return None;
        }
        let values: Vec<u8> = self.collection.sel_items.iter().map(|item| item.rating).collect();
        rating_from_values(&values)
    }

    /// 当前展示中的可评分条目（与 `rating_selection` 同源，确保选中数等于提交数）。
    fn rating_target_items(&self) -> Vec<(ItemId, u8)> {
        if self.collection.selection.len() == 1 {
            let Some((_, item, _)) = self.collection.sel_item.as_ref() else {
                return Vec::new();
            };
            if item.kind != ItemKind::Image {
                return Vec::new();
            }
            return vec![(item.id.clone(), item.rating)];
        }
        if self.collection.sel_items.is_empty()
            || self
                .collection
                .sel_items
                .iter()
                .any(|item| item.kind != ItemKind::Image)
        {
            return Vec::new();
        }
        let mut seen = HashSet::new();
        self.collection
            .sel_items
            .iter()
            .filter(|item| seen.insert(item.id.clone()))
            .map(|item| (item.id.clone(), item.rating))
            .collect()
    }

    /// 把关卡回包里的评分与评分状态同步：在飞用乐观值，不确定/回读失败用最后已确认值，
    /// 普通加载把磁盘值记为已确认（避免无关补丁/加载覆盖乐观值或落入未落盘中间值）。
    pub(crate) fn preserve_pending_rating(&mut self, item: &mut Item) {
        if self.rating_flow.is_pending(&item.id) {
            if let Some(rating) = self.displayed_rating(&item.id) {
                item.rating = rating;
            }
            return;
        }
        if self.rating_flow.is_uncertain(&item.id) {
            if let Some(rating) = self.rating_flow.confirmed_rating(&item.id) {
                item.rating = rating;
            }
            return;
        }
        self.rating_flow.set_confirmed(&item.id, item.rating);
    }

    /// 批量加载/补丁回包统一同步评分状态（多选列表也受在飞/不确定保护）。
    pub(crate) fn apply_rating_knowledge_to_items(&mut self, items: &mut [Item]) {
        for item in items {
            self.preserve_pending_rating(item);
        }
    }

    /// 当前界面上展示的条目评分（用于无关补丁回包时保护在飞评分）。
    pub(crate) fn displayed_rating(&self, id: &ItemId) -> Option<u8> {
        if let Some((current, item, _)) = &self.collection.sel_item
            && current == id
        {
            return Some(item.rating);
        }
        if let Some(item) = self.collection.sel_items.iter().find(|item| &item.id == id) {
            return Some(item.rating);
        }
        self.clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
            .filter(|item| &item.id == id)
            .map(|item| item.rating)
    }

    fn set_displayed_rating(&mut self, id: &ItemId, rating: u8) {
        if let Some((current, item, _)) = &mut self.collection.sel_item
            && current == id
        {
            item.rating = rating;
        }
        for item in &mut self.collection.sel_items {
            if &item.id == id {
                item.rating = rating;
            }
        }
        if let Some(clip) = &mut self.clip_reader
            && let Some(item) = clip.item.as_mut()
            && &item.id == id
        {
            item.rating = rating;
        }
    }

    /// 点击某颗星：同星再点清除；混合值点任意星统一设为该星。
    pub(crate) fn rate_selection(&mut self, star: u8, cx: &mut Context<Self>) {
        if !(1..=5).contains(&star) {
            return;
        }
        let Some((current, mixed)) = self.rating_selection() else {
            return;
        };
        let target = rating_click_value(current, mixed, star);
        self.set_rating_for_selection(target, cx);
    }

    fn set_rating_for_selection(&mut self, rating: u8, cx: &mut Context<Self>) {
        let targets = self.rating_target_items();
        if targets.is_empty() {
            return;
        }
        let mut ids = Vec::with_capacity(targets.len());
        let mut before = HashMap::with_capacity(targets.len());
        for (id, old) in &targets {
            ids.push(id.clone());
            before.insert(id.clone(), *old);
        }
        let id_set: HashSet<ItemId> = ids.iter().cloned().collect();
        // 先乐观更新右栏与多选缓存，点击反馈不等后台回包。
        if let Some((id, item, _)) = &mut self.collection.sel_item
            && id_set.contains(id)
        {
            item.rating = rating;
        }
        for item in &mut self.collection.sel_items {
            if id_set.contains(&item.id) {
                item.rating = rating;
            }
        }
        if let Some(clip) = &mut self.clip_reader
            && let Some(item) = clip.item.as_mut()
            && id_set.contains(&item.id)
        {
            item.rating = rating;
        }
        let request_id = self.rating_flow.begin(&ids, rating, before);
        let library_gen = self.clip_library_gen();
        self.bg.send(Job::RateSelection {
            library_gen,
            request_id,
            ids,
            rating,
        });
        // 评分筛选生效时，改分可能让当前条目离开视图：按既有离场节奏刷新列表。
        if self.navigation.conds.rating.is_some() {
            self.defer_query_after_exit();
        }
        cx.notify();
    }

    /// 应用评分回包：按库代次 / 请求 / 逐项最新序号校验，失败回读真实值并明确提示。
    pub(crate) fn apply_rating_saved(
        &mut self,
        library_gen: u64,
        request_id: u64,
        result: std::result::Result<Vec<RatingPatchOutcome>, String>,
        cx: &mut Context<Self>,
    ) {
        let Some((request, latest_ids)) = self.rating_flow.take_response(library_gen, request_id)
        else {
            return;
        };
        let reconciled = reconcile_rating_results(
            &request,
            &latest_ids,
            &result,
            self.rating_flow.confirmed_map(),
        );
        for (id, rating) in &reconciled.confirmed_updates {
            self.rating_flow.set_confirmed(id, *rating);
        }
        for (id, uncertain) in &reconciled.uncertain_updates {
            self.rating_flow.set_uncertain(id, *uncertain);
        }
        for (id, rating) in &reconciled.updates {
            self.set_displayed_rating(id, *rating);
        }
        if reconciled.saved > 0 || !reconciled.confirmed_updates.is_empty() {
            cloud_note_local_change!(self, cx);
        }
        if latest_ids.is_empty() {
            cx.notify();
            return;
        }
        if reconciled.failed > 0 {
            let title = if reconciled.saved > 0 {
                crate::i18n::t("评分部分保存失败")
            } else {
                crate::i18n::t("评分保存失败")
            };
            let first_error = reconciled.first_error.unwrap_or_default();
            let body = if reconciled.saved > 0 {
                crate::i18n::tf(
                    "已保存 {saved} 张，{failed} 张保存失败：{error}",
                    &[
                        ("saved", format!("{}", reconciled.saved)),
                        ("failed", format!("{}", reconciled.failed)),
                        ("error", first_error),
                    ],
                )
            } else {
                first_error
            };
            self.notify_important("rating-save", title, body, true, None);
        }
        if self.navigation.conds.rating.is_some() {
            self.defer_query_after_exit();
        }
        cx.notify();
    }

    /// 当前选中条目里是否有评分未确认项（用于右栏提示与刷新入口）。
    pub(crate) fn rating_uncertain(&self) -> bool {
        self.rating_target_items()
            .iter()
            .any(|(id, _)| self.rating_flow.is_uncertain(id))
    }

    /// 当前选中条目是否有刷新读取在飞（避免重复触发）。
    pub(crate) fn rating_refreshing(&self) -> bool {
        self.rating_target_items()
            .iter()
            .any(|(id, _)| self.rating_flow.is_refreshing(id))
    }

    /// 用户点击「刷新」：只读后台当前真实条目，不写库；只刷新未确认项。
    pub(crate) fn refresh_rating_selection(&mut self, cx: &mut Context<Self>) {
        if self.rating_target_items().is_empty() {
            return;
        }
        let ids: Vec<ItemId> = self
            .rating_target_items()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| self.rating_flow.is_uncertain(id))
            .collect();
        if ids.is_empty() {
            return;
        }
        let request_id = self.rating_flow.begin_refresh(&ids);
        self.bg.send(Job::RefreshRatings {
            library_gen: self.clip_library_gen(),
            request_id,
            ids,
        });
        cx.notify();
    }

    /// 应用评分刷新回包：库代次/请求/在飞保存校验后，用真实条目更新确认值并清除不确定。
    pub(crate) fn apply_ratings_refreshed(
        &mut self,
        library_gen: u64,
        request_id: u64,
        result: std::result::Result<Vec<(ItemId, Option<Item>)>, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(ids) = self.rating_flow.take_refresh(library_gen, request_id) else {
            return;
        };
        let mut refreshed = 0usize;
        match result {
            Ok(entries) => {
                let mut missing = 0usize;
                for id in &ids {
                    let item = entries
                        .iter()
                        .find(|(item_id, _)| item_id == id)
                        .and_then(|(_, item)| item.as_ref());
                    match item {
                        Some(item) => {
                            if let Some(rating) =
                                self.rating_flow.apply_refresh_value(id, Some(item.rating))
                            {
                                self.set_displayed_rating(id, rating);
                                refreshed += 1;
                            }
                        }
                        None => {
                            self.rating_flow.apply_refresh_value(id, None);
                            missing += 1;
                        }
                    }
                }
                if missing > 0 {
                    self.notify_important(
                        "rating-refresh",
                        crate::i18n::t("评分刷新失败"),
                        crate::i18n::t("未能读取当前评分").to_string(),
                        true,
                        None,
                    );
                } else if refreshed > 0 {
                    self.show_notice(crate::i18n::t("已刷新评分").to_string());
                }
            }
            Err(error) => {
                for id in &ids {
                    self.rating_flow.set_uncertain(id, true);
                }
                self.notify_important(
                    "rating-refresh",
                    crate::i18n::t("评分刷新失败"),
                    crate::error_copy::humanize(&error),
                    true,
                    None,
                );
            }
        }
        if refreshed > 0 && self.navigation.conds.rating.is_some() {
            self.defer_query_after_exit();
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/rating_tests.rs"]
mod tests;
