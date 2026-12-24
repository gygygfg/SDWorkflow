use std::collections::HashSet;
use std::sync::Arc;

use sdw_domain::asset::{Asset, AssetLabel, ReviewState};
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{AssetId, ProjectId};
use sdw_domain::review::{ReviewAction, ReviewNote};

use crate::error::AppError;
use crate::ports::{AssetRepo, ReviewRepo, SharedEventSink};

/// 一次最多批量审阅多少个素材。
pub const MAX_BATCH_REVIEWS: usize = 100;

pub struct ReviewService {
    assets: Arc<dyn AssetRepo>,
    reviews: Arc<dyn ReviewRepo>,
    events: SharedEventSink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchReviewItem {
    pub asset_id: AssetId,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchReviewOutcome {
    pub items: Vec<BatchReviewItem>,
    pub ok_count: usize,
    pub failed_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewSummary {
    pub pending: usize,
    pub approved: usize,
    pub rejected: usize,
    pub rework: usize,
    pub total: usize,
}

impl ReviewService {
    pub fn new(
        assets: Arc<dyn AssetRepo>,
        reviews: Arc<dyn ReviewRepo>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            assets,
            reviews,
            events,
        }
    }

    pub fn review(
        &self,
        asset_id: AssetId,
        action: ReviewAction,
        note: impl Into<String>,
    ) -> Result<(Asset, ReviewNote), AppError> {
        self.review_in(asset_id, action, note, None, None, "user")
    }

    pub fn review_with_parameters(
        &self,
        asset_id: AssetId,
        action: ReviewAction,
        note: impl Into<String>,
        parameters: Option<serde_json::Value>,
    ) -> Result<(Asset, ReviewNote), AppError> {
        self.review_in(asset_id, action, note, parameters, None, "user")
    }

    /// 系统按配置自动通过（例如手动导入后自动审阅通过），标签来源记为 `auto`。
    pub fn auto_approve(&self, asset_id: AssetId) -> Result<(Asset, ReviewNote), AppError> {
        self.review_in(asset_id, ReviewAction::Approve, "", None, None, "auto")
    }

    /// 批量审阅：逐项返回结果，单项失败（不存在、已终态、不属于该工程）不中断。
    pub fn review_many(
        &self,
        asset_ids: &[AssetId],
        action: ReviewAction,
        note: &str,
        project_id: Option<ProjectId>,
    ) -> Result<BatchReviewOutcome, AppError> {
        self.review_many_with_parameters(asset_ids, action, note, None, project_id)
    }

    pub fn review_many_with_parameters(
        &self,
        asset_ids: &[AssetId],
        action: ReviewAction,
        note: &str,
        parameters: Option<serde_json::Value>,
        project_id: Option<ProjectId>,
    ) -> Result<BatchReviewOutcome, AppError> {
        if asset_ids.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "至少选择一个素材",
            )));
        }
        if asset_ids.len() > MAX_BATCH_REVIEWS {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!("一次最多审阅 {MAX_BATCH_REVIEWS} 个素材"),
            )));
        }
        let parameters = sdw_domain::review::validate_rework_parameters(action, parameters)?;
        let mut unique = HashSet::new();
        for id in asset_ids {
            if !unique.insert(*id) {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    format!("素材 {id} 重复出现"),
                )));
            }
        }

        let mut items = Vec::with_capacity(asset_ids.len());
        for id in asset_ids {
            match self.review_in(
                *id,
                action,
                note.to_string(),
                parameters.clone(),
                project_id,
                "user",
            ) {
                Ok(_) => items.push(BatchReviewItem {
                    asset_id: *id,
                    error: None,
                }),
                Err(error) => items.push(BatchReviewItem {
                    asset_id: *id,
                    error: Some(error.to_string()),
                }),
            }
        }
        let ok_count = items.iter().filter(|item| item.error.is_none()).count();
        let failed_count = items.len() - ok_count;
        Ok(BatchReviewOutcome {
            items,
            ok_count,
            failed_count,
        })
    }

    /// 审阅汇总：按 `asset.review_state` 缓存统计，审阅页顶部用。
    pub fn summary(&self, project_id: ProjectId) -> Result<ReviewSummary, AppError> {
        let assets = self.assets.list_by_project(&project_id, 100_000, None)?;
        let count = |state: ReviewState| {
            assets
                .iter()
                .filter(|asset| asset.review_state == state)
                .count()
        };
        Ok(ReviewSummary {
            pending: count(ReviewState::Pending),
            approved: count(ReviewState::Approved),
            rejected: count(ReviewState::Rejected),
            rework: count(ReviewState::Rework),
            total: assets.len(),
        })
    }

    fn review_in(
        &self,
        asset_id: AssetId,
        action: ReviewAction,
        note: impl Into<String>,
        parameters: Option<serde_json::Value>,
        project_id: Option<ProjectId>,
        source: &str,
    ) -> Result<(Asset, ReviewNote), AppError> {
        let mut asset = self
            .assets
            .get(&asset_id)?
            .ok_or_else(|| AppError::not_found(format!("素材 {asset_id} 不存在")))?;
        if let Some(project_id) = project_id {
            if asset.project_id != project_id {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    format!("素材 {asset_id} 不属于工程 {project_id}"),
                )));
            }
        }
        let review_note = asset.apply_review_with_parameters(action, &note.into(), parameters)?;

        let now = sdw_domain::time::now_ms();
        for label in self.assets.labels(&asset_id)? {
            if label.is_active() && label.key == "review" {
                self.assets
                    .remove_label(&asset_id, &label.key, &label.value, now)?;
            }
        }
        let label = AssetLabel::new("review", action.target_state().as_str(), source)?;
        self.assets.add_label(&asset_id, &label)?;
        self.assets
            .set_review_state(&asset_id, asset.review_state)?;
        self.reviews.add_note(&review_note)?;

        self.events
            .publish(EventTopic::Review, Some(asset.project_id.to_string()));
        self.events
            .publish(EventTopic::Assets, Some(asset.project_id.to_string()));
        Ok((asset, review_note))
    }

    pub fn notes(&self, asset_id: AssetId) -> Result<Vec<ReviewNote>, AppError> {
        self.assets
            .get(&asset_id)?
            .ok_or_else(|| AppError::not_found(format!("素材 {asset_id} 不存在")))?;
        Ok(self.reviews.notes(&asset_id)?)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use sdw_domain::asset::{AssetKind, ReviewState};
    use sdw_domain::ids::ProjectId;

    use super::*;
    use crate::ports::{RepoError, RepoResult};

    #[derive(Default)]
    struct FakeAssets {
        rows: Mutex<BTreeMap<String, Asset>>,
        labels: Mutex<BTreeMap<String, Vec<AssetLabel>>>,
    }

    impl AssetRepo for FakeAssets {
        fn insert(&self, asset: &Asset) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(asset.id.to_string(), asset.clone());
            Ok(())
        }
        fn list_by_project(
            &self,
            project_id: &ProjectId,
            _limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<Asset>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|asset| asset.project_id == *project_id)
                .cloned()
                .collect())
        }
        fn find_by_hash(&self, _project_id: &ProjectId, _hash: &str) -> RepoResult<Option<Asset>> {
            Ok(None)
        }
        fn get(&self, id: &AssetId) -> RepoResult<Option<Asset>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn labels(&self, asset_id: &AssetId) -> RepoResult<Vec<AssetLabel>> {
            Ok(self
                .labels
                .lock()
                .unwrap()
                .get(&asset_id.to_string())
                .cloned()
                .unwrap_or_default())
        }
        fn add_label(&self, asset_id: &AssetId, label: &AssetLabel) -> RepoResult<()> {
            self.labels
                .lock()
                .unwrap()
                .entry(asset_id.to_string())
                .or_default()
                .push(label.clone());
            Ok(())
        }
        fn remove_label(
            &self,
            asset_id: &AssetId,
            key: &str,
            value: &str,
            removed_at: i64,
        ) -> RepoResult<()> {
            let mut all = self.labels.lock().unwrap();
            let Some(label) = all.get_mut(&asset_id.to_string()).and_then(|items| {
                items
                    .iter_mut()
                    .find(|l| l.key == key && l.value == value && l.is_active())
            }) else {
                return Err(RepoError::NotFound(format!("{key}={value}")));
            };
            label.removed_at = Some(removed_at);
            Ok(())
        }
        fn set_review_state(&self, asset_id: &AssetId, state: ReviewState) -> RepoResult<()> {
            let mut rows = self.rows.lock().unwrap();
            let Some(asset) = rows.get_mut(&asset_id.to_string()) else {
                return Err(RepoError::NotFound(asset_id.to_string()));
            };
            asset.review_state = state;
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeReviews {
        notes: Mutex<Vec<ReviewNote>>,
    }

    impl ReviewRepo for FakeReviews {
        fn add_note(&self, note: &ReviewNote) -> RepoResult<()> {
            self.notes.lock().unwrap().push(note.clone());
            Ok(())
        }
        fn notes(&self, asset_id: &AssetId) -> RepoResult<Vec<ReviewNote>> {
            Ok(self
                .notes
                .lock()
                .unwrap()
                .iter()
                .filter(|note| note.asset_id == *asset_id)
                .cloned()
                .collect())
        }
    }

    #[derive(Default)]
    struct FakeEvents {
        count: Mutex<usize>,
    }

    impl crate::ports::EventSink for FakeEvents {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {
            *self.count.lock().unwrap() += 1;
        }
    }

    fn setup() -> (
        ReviewService,
        Arc<FakeAssets>,
        Arc<FakeReviews>,
        Arc<FakeEvents>,
        Asset,
    ) {
        let assets = Arc::new(FakeAssets::default());
        let reviews = Arc::new(FakeReviews::default());
        let events = Arc::new(FakeEvents::default());
        let svc = ReviewService::new(assets.clone(), reviews.clone(), events.clone());
        let asset = Asset::new(
            AssetId::new(),
            ProjectId::new(),
            None,
            AssetKind::Image,
            "h",
            "a.png",
            1,
        )
        .unwrap();
        AssetRepo::insert(&*assets, &asset).unwrap();
        (svc, assets, reviews, events, asset)
    }

    #[test]
    fn approve_writes_label_state_and_note() {
        let (svc, assets, reviews, events, asset) = setup();
        let (updated, note) = svc.review(asset.id, ReviewAction::Approve, "").unwrap();
        assert_eq!(updated.review_state, ReviewState::Approved);
        assert_eq!(note.action, ReviewAction::Approve);
        let labels = AssetRepo::labels(&*assets, &asset.id).unwrap();
        assert!(labels
            .iter()
            .any(|l| l.is_active() && l.key == "review" && l.value == "approved"));
        assert_eq!(reviews.notes(&asset.id).unwrap().len(), 1);
        assert_eq!(*events.count.lock().unwrap(), 2);
    }

    #[test]
    fn rework_allows_empty_note_and_replaces_previous_review_label() {
        let (svc, assets, reviews, _events, asset) = setup();
        svc.review(asset.id, ReviewAction::Approve, "").unwrap();
        let (_, empty) = svc.review(asset.id, ReviewAction::Rework, "  ").unwrap();
        assert!(empty.note.is_empty());
        svc.review(asset.id, ReviewAction::Approve, "").unwrap();
        let (_, note) = svc
            .review_with_parameters(
                asset.id,
                ReviewAction::Rework,
                "重画",
                Some(serde_json::json!({
                    "prompt": "fix hands",
                    "width": 1280,
                    "height": 720,
                    "duration_s": 6,
                    "fps": 24,
                    "seed": 9
                })),
            )
            .unwrap();
        assert_eq!(note.parameters.as_ref().unwrap()["width"], 1280);
        assert_eq!(
            reviews.notes(&asset.id).unwrap().last().unwrap().parameters,
            note.parameters
        );
        let labels = AssetRepo::labels(&*assets, &asset.id).unwrap();
        let active: Vec<_> = labels.iter().filter(|l| l.is_active()).collect();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].value, "rework");
        assert_eq!(active[0].source, "user");
    }

    #[test]
    fn auto_approve_marks_system_source() {
        let (svc, assets, reviews, _events, asset) = setup();
        let (updated, note) = svc.auto_approve(asset.id).unwrap();
        assert_eq!(updated.review_state, ReviewState::Approved);
        assert_eq!(note.action, ReviewAction::Approve);
        assert_eq!(reviews.notes(&asset.id).unwrap().len(), 1);
        let labels = AssetRepo::labels(&*assets, &asset.id).unwrap();
        let active: Vec<_> = labels.iter().filter(|l| l.is_active()).collect();
        assert_eq!(active[0].value, "approved");
        assert_eq!(active[0].source, "auto");
    }

    fn extra_asset(project_id: ProjectId, hash: &str) -> Asset {
        Asset::new(
            AssetId::new(),
            project_id,
            None,
            AssetKind::Image,
            hash,
            format!("{hash}.png"),
            1,
        )
        .unwrap()
    }

    #[test]
    fn batch_review_is_partial_and_validated() {
        let (svc, assets, _reviews, _events, first) = setup();
        let second = extra_asset(first.project_id, "h2");
        let third = extra_asset(first.project_id, "h3");
        for asset in [&second, &third] {
            AssetRepo::insert(&*assets, asset).unwrap();
        }

        // 第一个先通过，批量再通过 → 该项失败。
        svc.review(first.id, ReviewAction::Approve, "").unwrap();
        let outcome = svc
            .review_many(
                &[first.id, second.id, third.id],
                ReviewAction::Approve,
                "",
                Some(first.project_id),
            )
            .unwrap();
        assert_eq!(outcome.ok_count, 2);
        assert_eq!(outcome.failed_count, 1);
        assert!(outcome.items[0].error.is_some());
        assert_eq!(outcome.items[1].asset_id, second.id);

        // 不属于该工程 → 只记该项。
        let other = extra_asset(ProjectId::new(), "h4");
        AssetRepo::insert(&*assets, &other).unwrap();
        let outcome = svc
            .review_many(
                &[second.id, other.id],
                ReviewAction::Rework,
                "重画手部",
                Some(first.project_id),
            )
            .unwrap();
        assert_eq!(outcome.ok_count, 1);
        assert_eq!(outcome.failed_count, 1);
        assert!(outcome.items[1]
            .error
            .as_deref()
            .unwrap()
            .contains("不属于"));

        for case in [
            Vec::new(),
            vec![second.id, second.id],
            (0..101).map(|_| AssetId::new()).collect(),
        ] {
            assert!(svc
                .review_many(&case, ReviewAction::Approve, "", None)
                .is_err());
        }
        // 打回和修改都不要求填写原因。
        svc.review_many(&[second.id], ReviewAction::Reject, "", None)
            .unwrap();
        assert!(
            svc.review_many(&[second.id], ReviewAction::Rework, "", None)
                .unwrap()
                .ok_count
                == 1
        );
        // 修改参数不合法时整个批量请求拒绝，不留下部分更新。
        assert!(svc
            .review_many_with_parameters(
                &[second.id],
                ReviewAction::Rework,
                "重画",
                Some(serde_json::json!({"fps": 0})),
                None,
            )
            .is_err());
    }

    #[test]
    fn summary_counts_states_for_one_project() {
        let (svc, assets, _reviews, _events, first) = setup();
        let second = extra_asset(first.project_id, "h2");
        let third = extra_asset(first.project_id, "h3");
        AssetRepo::insert(&*assets, &second).unwrap();
        AssetRepo::insert(&*assets, &third).unwrap();
        let other = extra_asset(ProjectId::new(), "h4");
        AssetRepo::insert(&*assets, &other).unwrap();

        svc.review(first.id, ReviewAction::Approve, "").unwrap();
        svc.review(second.id, ReviewAction::Reject, "").unwrap();
        let summary = svc.summary(first.project_id).unwrap();
        assert_eq!(summary.total, 3);
        assert_eq!(summary.approved, 1);
        assert_eq!(summary.rejected, 1);
        assert_eq!(summary.pending, 1);
        assert_eq!(summary.rework, 0);
    }

    #[test]
    fn same_state_is_conflict_and_missing_asset_is_not_found() {
        let (svc, _assets, _reviews, _events, asset) = setup();
        svc.review(asset.id, ReviewAction::Approve, "").unwrap();
        assert!(svc.review(asset.id, ReviewAction::Approve, "").is_err());
        assert!(svc
            .review(AssetId::new(), ReviewAction::Approve, "")
            .is_err());
    }
}
