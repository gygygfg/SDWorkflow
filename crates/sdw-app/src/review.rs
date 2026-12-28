use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{Map, Value};

use sdw_domain::asset::{Asset, AssetKind, AssetLabel, ReviewState};
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{AssetId, JobId, ProjectId};
use sdw_domain::job::{Job, JobKind};
use sdw_domain::review::{ReviewAction, ReviewNote};

use crate::error::AppError;
use crate::job::{JobService, NewJob, REVISION_ASSET_ID_KEY};
use crate::ports::{AssetRepo, JobRepo, ReviewRepo, SharedEventSink};
use crate::prompt::PromptRefiner;

/// 一次最多批量审阅多少个素材。
pub const MAX_BATCH_REVIEWS: usize = 100;

pub struct ReviewService {
    assets: Arc<dyn AssetRepo>,
    reviews: Arc<dyn ReviewRepo>,
    events: SharedEventSink,
    jobs: Option<Arc<dyn JobRepo>>,
    job_service: Option<Arc<JobService>>,
    refiner: Option<Arc<PromptRefiner>>,
}

const GENERATION_METADATA_KEYS: &[&str] = &[
    "origin",
    "operation",
    "job_id",
    "mime",
    "name",
    "review",
    "quality",
    "media",
    "hash",
    "revision",
    "created_at",
    "updated_at",
    "prompt_session_id",
    "agent_session_id",
    "revision_of",
    "revision_asset_id",
    "revision_request",
    "revision_index",
    "execution",
    "project_id",
    "scope",
    "workspace",
];

fn is_parameter_secret(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "api_key",
        "apikey",
        "secret",
        "token",
        "password",
        "cookie",
        "credential",
        "authorization",
        "private_key",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn parameter_key_allowed(key: &str) -> bool {
    !key.starts_with('_') && !GENERATION_METADATA_KEYS.contains(&key) && !is_parameter_secret(key)
}

fn clean_parameter_value(value: &Value, depth: usize) -> Option<Value> {
    if depth > 8 {
        return None;
    }
    match value {
        Value::String(text) => (text.len() <= 1024 && !text.trim_start().starts_with("data:"))
            .then(|| Value::String(text.clone())),
        Value::Number(_) | Value::Bool(_) | Value::Null => Some(value.clone()),
        Value::Array(items) => {
            let values = items
                .iter()
                .map(|item| clean_parameter_value(item, depth + 1))
                .collect::<Option<Vec<_>>>()?;
            Some(Value::Array(values))
        }
        Value::Object(object) => {
            let mut clean = Map::new();
            for (key, item) in object {
                if !parameter_key_allowed(key) {
                    continue;
                }
                if let Some(value) = clean_parameter_value(item, depth + 1) {
                    clean.insert(key.clone(), value);
                }
            }
            Some(Value::Object(clean))
        }
    }
}

fn scalar_label(key: &str, value: &str) -> Value {
    let trimmed = value.trim();
    if matches!(trimmed, "true" | "false") {
        return Value::Bool(trimmed == "true");
    }
    if !trimmed.is_empty()
        && trimmed.len() <= 32
        && !(trimmed.len() > 1 && trimmed.starts_with('0') && !trimmed.starts_with("0."))
    {
        if let Ok(integer) = trimmed.parse::<i64>() {
            return Value::from(integer);
        }
        if let Ok(number) = trimmed.parse::<f64>() {
            if number.is_finite() {
                return serde_json::Number::from_f64(number)
                    .map(Value::Number)
                    .unwrap_or_else(|| Value::String(key.to_string()));
            }
        }
    }
    clean_parameter_value(&Value::String(value.to_string()), 0)
        .unwrap_or_else(|| Value::String(value.chars().take(1024).collect()))
}

/// 从系统标签和原作业输入还原一套可交给 AI 的生成参数。
pub fn generation_parameter_seed(labels: &[AssetLabel], input: &Value) -> Value {
    let mut values = input
        .as_object()
        .and_then(|_| clean_parameter_value(input, 0))
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    for label in labels.iter().filter(|label| label.is_active()) {
        if parameter_key_allowed(&label.key) && !label.value.trim().is_empty() {
            values.insert(label.key.clone(), scalar_label(&label.key, &label.value));
        }
    }
    Value::Object(values)
}

/// 修改作业至少需要一个可执行的提示词或结构化提示词请求。
fn has_usable_prompt(parameters: &Value) -> bool {
    let Some(object) = parameters.as_object() else {
        return false;
    };
    object
        .get("prompt")
        .and_then(Value::as_str)
        .is_some_and(|prompt| !prompt.trim().is_empty())
        || object
            .get("prompt_request")
            .is_some_and(|value| !value.is_null())
}

/// 模型细化参数时可能把已有提示词写成空字符串；空值不能覆盖首版/用户提示词。
fn restore_prompt_fallback(parameters: &mut Value, fallback: &Value) {
    if has_usable_prompt(parameters) {
        return;
    }
    let Some(target) = parameters.as_object_mut() else {
        return;
    };
    let Some(source) = fallback.as_object() else {
        return;
    };
    if let Some(prompt) = source
        .get("prompt")
        .and_then(Value::as_str)
        .filter(|prompt| !prompt.trim().is_empty())
    {
        target.insert("prompt".into(), Value::String(prompt.to_string()));
        return;
    }
    if let Some(request) = source
        .get("prompt_request")
        .filter(|value| !value.is_null())
    {
        target.insert("prompt_request".into(), request.clone());
    }
}

/// 用户与 AI 可调整画面参数；用户显式选择的新渠道/模型生效，未填写时沿用首次生成。
pub fn merge_generation_parameters(original: &Value, user: Option<&Value>) -> Value {
    let mut merged = original
        .as_object()
        .and_then(|_| clean_parameter_value(original, 0))
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    if let Some(user) = user.and_then(|value| clean_parameter_value(value, 0)) {
        if let Some(object) = user.as_object() {
            for (key, value) in object {
                if matches!(key.as_str(), "provider" | "model")
                    && value.as_str().is_some_and(|text| text.trim().is_empty())
                {
                    continue;
                }
                merged.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(merged)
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

struct PreparedRework {
    parameters: Value,
    source_job: Option<Job>,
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
            jobs: None,
            job_service: None,
            refiner: None,
        }
    }

    /// 装配首版参数读取与文本模型细化能力；未装配时保留确定性合并结果。
    pub fn with_rework_parameters(
        mut self,
        jobs: Arc<dyn JobRepo>,
        refiner: Arc<PromptRefiner>,
    ) -> Self {
        self.jobs = Some(jobs);
        self.refiner = Some(refiner);
        self
    }

    /// 装配修改作业创建入口；审阅提交修改后由系统自动排队，worker 直接领取。
    pub fn with_job_service(mut self, jobs: Arc<JobService>) -> Self {
        self.job_service = Some(jobs);
        self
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

    /// HTTP 入口使用的异步审阅：修改动作会先基于首版参数和用户改动让文本模型重设参数。
    pub async fn review_with_parameters_async(
        &self,
        asset_id: AssetId,
        action: ReviewAction,
        note: impl Into<String>,
        parameters: Option<Value>,
    ) -> Result<(Asset, ReviewNote), AppError> {
        let note = note.into();
        if action != ReviewAction::Rework {
            return self.review_in(asset_id, action, note, parameters, None, "user");
        }
        let prepared = self
            .prepare_rework_parameters(asset_id, parameters, &note, None)
            .await?;
        let (asset, review_note) = self.review_in(
            asset_id,
            action,
            note,
            Some(prepared.parameters.clone()),
            None,
            "user",
        )?;
        self.enqueue_rework_job(&asset, &review_note, &prepared)?;
        Ok((asset, review_note))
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

    /// 批量异步审阅：每个修改素材都以自己的首版参数为基准，单条 AI 细化失败只影响该项。
    pub async fn review_many_with_parameters_async(
        &self,
        asset_ids: &[AssetId],
        action: ReviewAction,
        note: &str,
        parameters: Option<Value>,
        project_id: Option<ProjectId>,
    ) -> Result<BatchReviewOutcome, AppError> {
        if action != ReviewAction::Rework {
            return self
                .review_many_with_parameters(asset_ids, action, note, parameters, project_id);
        }
        validate_batch_review_shape(asset_ids)?;
        sdw_domain::review::validate_rework_parameters(action, parameters.clone())?;

        let mut items = Vec::with_capacity(asset_ids.len());
        for id in asset_ids {
            let result = match self
                .prepare_rework_parameters(*id, parameters.clone(), note, project_id)
                .await
            {
                Ok(prepared) => self
                    .review_in(
                        *id,
                        action,
                        note.to_string(),
                        Some(prepared.parameters.clone()),
                        project_id,
                        "user",
                    )
                    .and_then(|(asset, review_note)| {
                        self.enqueue_rework_job(&asset, &review_note, &prepared)?;
                        Ok((asset, review_note))
                    }),
                Err(error) => Err(error),
            };
            items.push(match result {
                Ok(_) => BatchReviewItem {
                    asset_id: *id,
                    error: None,
                },
                Err(error) => BatchReviewItem {
                    asset_id: *id,
                    error: Some(error.to_string()),
                },
            });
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

    async fn prepare_rework_parameters(
        &self,
        asset_id: AssetId,
        user_parameters: Option<Value>,
        note: &str,
        project_id: Option<ProjectId>,
    ) -> Result<PreparedRework, AppError> {
        let user_parameters =
            sdw_domain::review::validate_rework_parameters(ReviewAction::Rework, user_parameters)?;
        let asset = self
            .assets
            .get(&asset_id)?
            .ok_or_else(|| AppError::not_found(format!("素材 {asset_id} 不存在")))?;
        rework_job_kind(asset.kind)?;
        if let Some(project_id) = project_id {
            if asset.project_id != project_id {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    format!("素材 {asset_id} 不属于工程 {project_id}"),
                )));
            }
        }

        let mut versions = match asset.slot_id {
            Some(slot_id) => self.assets.list_by_slot(&asset.project_id, &slot_id)?,
            None => Vec::new(),
        };
        if !versions.iter().any(|item| item.id == asset.id) {
            versions.push(asset.clone());
        }
        versions.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        let first = versions.first().unwrap_or(&asset);
        let labels = self.assets.labels(&first.id)?;
        // 首版可能是用户导入的底图（没有 job_id），种子仍取首版标签；
        // 但提示词/原参数要回退到同一版本槽里最近一个有生成作业的版本，避免修改作业丢失原提示词。
        let source_job = versions.iter().rev().find_map(|version| {
            let labels = self.assets.labels(&version.id).ok()?;
            labels
                .iter()
                .find(|label| label.is_active() && label.key == "job_id")
                .and_then(|label| label.value.parse::<JobId>().ok())
                .and_then(|job_id| self.job_by_id(job_id))
                .filter(|job| job.project_id == version.project_id)
        });
        let job_input = source_job
            .as_ref()
            .map(|job| job.input.clone())
            .unwrap_or(Value::Null);
        let original = generation_parameter_seed(&labels, &job_input);
        let mut candidate = sdw_domain::review::validate_rework_parameters(
            ReviewAction::Rework,
            Some(merge_generation_parameters(
                &original,
                user_parameters.as_ref(),
            )),
        )?
        .unwrap_or_else(|| Value::Object(Map::new()));
        restore_prompt_fallback(&mut candidate, &original);

        let validate_job_prompt = |parameters: &Value| -> Result<(), AppError> {
            if self.job_service.is_some()
                && matches!(asset.kind, AssetKind::Image | AssetKind::Video)
                && !has_usable_prompt(parameters)
                && note.trim().is_empty()
            {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    "修改需要填写修改要求或提示词",
                )));
            }
            Ok(())
        };

        if note.trim().is_empty() && !has_rework_parameters(&user_parameters) {
            validate_job_prompt(&candidate)?;
            return Ok(PreparedRework {
                parameters: candidate,
                source_job,
            });
        }
        let Some(refiner) = self.refiner.as_ref() else {
            validate_job_prompt(&candidate)?;
            return Ok(PreparedRework {
                parameters: candidate,
                source_job,
            });
        };
        let mut parameters = refiner
            .reset_rework_parameters(
                asset.project_id,
                asset.kind.as_str(),
                &original,
                &candidate,
                note,
                &asset_id.to_string(),
            )
            .await?;
        restore_prompt_fallback(&mut parameters, &candidate);
        restore_prompt_fallback(&mut parameters, &original);
        validate_job_prompt(&parameters)?;
        Ok(PreparedRework {
            parameters,
            source_job,
        })
    }

    fn job_by_id(&self, job_id: JobId) -> Option<Job> {
        self.jobs
            .as_ref()
            .and_then(|jobs| jobs.get(&job_id).ok().flatten())
            .or_else(|| {
                self.job_service
                    .as_ref()
                    .and_then(|jobs| jobs.get(job_id).ok())
            })
    }

    fn enqueue_rework_job(
        &self,
        asset: &Asset,
        review_note: &ReviewNote,
        prepared: &PreparedRework,
    ) -> Result<(), AppError> {
        let Some(jobs) = self.job_service.as_ref() else {
            return Ok(());
        };
        let kind = rework_job_kind(asset.kind)?;
        let mut input = prepared.parameters.as_object().cloned().unwrap_or_default();
        // 审阅修改的是当前这条素材本身：图片修改必须以被修改素材作为底图（图生图/局部编辑），
        // 不能因为首版是文生图或底图字段缺失就退化成文生图重新画一个不同的人物。
        if asset.kind == AssetKind::Image {
            input.insert("asset_id".into(), Value::String(asset.id.to_string()));
        }
        if !input
            .get("prompt")
            .and_then(Value::as_str)
            .is_some_and(|prompt| !prompt.trim().is_empty())
            && !input
                .get("prompt_request")
                .is_some_and(|value| !value.is_null())
        {
            if let Some(source) = prepared.source_job.as_ref() {
                if let Some(prompt) = source
                    .input
                    .get("prompt")
                    .and_then(Value::as_str)
                    .filter(|prompt| !prompt.trim().is_empty())
                {
                    input.insert("prompt".into(), Value::String(prompt.to_string()));
                } else if let Some(request) = source
                    .input
                    .get("prompt_request")
                    .filter(|value| !value.is_null())
                {
                    input.insert("prompt_request".into(), request.clone());
                }
            }
        }
        if input
            .get("prompt")
            .and_then(Value::as_str)
            .is_none_or(|prompt| prompt.trim().is_empty())
            && !input
                .get("prompt_request")
                .is_some_and(|value| !value.is_null())
            && !review_note.note.trim().is_empty()
        {
            input.insert(
                "prompt".into(),
                Value::String(review_note.note.trim().to_string()),
            );
        }
        let has_prompt = input
            .get("prompt")
            .and_then(Value::as_str)
            .is_some_and(|prompt| !prompt.trim().is_empty())
            || input
                .get("prompt_request")
                .is_some_and(|value| !value.is_null());
        if matches!(asset.kind, AssetKind::Image | AssetKind::Video) && !has_prompt {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "修改需要填写修改要求或提示词",
            )));
        }
        if let Some(source) = prepared.source_job.as_ref() {
            input
                .entry("revision_of")
                .or_insert_with(|| Value::String(source.id.to_string()));
            if let Some(session) = source
                .input
                .get("prompt_session_id")
                .filter(|value| value.is_string())
            {
                input
                    .entry("prompt_session_id")
                    .or_insert_with(|| session.clone());
            }
        }
        if !review_note.note.trim().is_empty() {
            input.insert(
                "revision_request".into(),
                Value::String(review_note.note.trim().to_string()),
            );
        }
        input.insert(
            REVISION_ASSET_ID_KEY.into(),
            Value::String(asset.id.to_string()),
        );
        jobs.create_internal(NewJob {
            project_id: asset.project_id,
            kind,
            input: Value::Object(input),
        })?;
        Ok(())
    }

    pub fn notes(&self, asset_id: AssetId) -> Result<Vec<ReviewNote>, AppError> {
        self.assets
            .get(&asset_id)?
            .ok_or_else(|| AppError::not_found(format!("素材 {asset_id} 不存在")))?;
        Ok(self.reviews.notes(&asset_id)?)
    }
}

fn has_rework_parameters(parameters: &Option<Value>) -> bool {
    parameters
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(|object| !object.is_empty())
}

fn validate_batch_review_shape(asset_ids: &[AssetId]) -> Result<(), AppError> {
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
    let mut unique = HashSet::new();
    for id in asset_ids {
        if !unique.insert(*id) {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!("素材 {id} 重复出现"),
            )));
        }
    }
    Ok(())
}

fn rework_job_kind(kind: AssetKind) -> Result<JobKind, AppError> {
    match kind {
        AssetKind::Image => Ok(JobKind::Image),
        AssetKind::Video => Ok(JobKind::Video),
        AssetKind::Audio => Ok(JobKind::Audio),
        AssetKind::Text => Ok(JobKind::Text),
        AssetKind::Other => Err(AppError::Domain(sdw_domain::DomainError::validation(
            "其它类型素材暂不支持提交修改任务",
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use sdw_domain::asset::{AssetKind, ReviewState};
    use sdw_domain::ids::{ProjectId, SlotId};

    use super::*;
    use crate::job::JobService;
    use crate::ports::{JobRepo, RepoError, RepoResult};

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
        fn list_by_slot(&self, project_id: &ProjectId, slot_id: &SlotId) -> RepoResult<Vec<Asset>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|asset| {
                    asset.project_id == *project_id && asset.slot_id.as_ref() == Some(slot_id)
                })
                .cloned()
                .collect())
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
    struct FakeJobs {
        rows: Mutex<Vec<Job>>,
    }

    impl JobRepo for FakeJobs {
        fn insert(&self, job: &Job) -> RepoResult<()> {
            self.rows.lock().unwrap().push(job.clone());
            Ok(())
        }
        fn list(
            &self,
            project_id: Option<&ProjectId>,
            _limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<Job>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .filter(|job| project_id.is_none_or(|id| job.project_id == *id))
                .cloned()
                .collect())
        }
        fn get(&self, id: &JobId) -> RepoResult<Option<Job>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|job| job.id == *id)
                .cloned())
        }
        fn update(&self, job: &Job) -> RepoResult<bool> {
            let mut rows = self.rows.lock().unwrap();
            if let Some(existing) = rows.iter_mut().find(|item| item.id == job.id) {
                *existing = job.clone();
                return Ok(true);
            }
            Ok(false)
        }
        fn claim_next(&self) -> RepoResult<Option<Job>> {
            Ok(None)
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
    fn rework_parameters_allow_explicit_model_override_and_keep_original_when_omitted() {
        let original = serde_json::json!({
            "prompt": "原画面",
            "provider": "ark",
            "model": "doubao-seedream-5-0-pro-260628",
            "width": 1024
        });
        let merged = merge_generation_parameters(
            &original,
            Some(&serde_json::json!({
                "provider": "minimax",
                "model": "another-model",
                "width": 1280
            })),
        );
        assert_eq!(merged["provider"], "minimax");
        assert_eq!(merged["model"], "another-model");
        assert_eq!(merged["width"], 1280);

        let inherited =
            merge_generation_parameters(&original, Some(&serde_json::json!({"width": 1536})));
        assert_eq!(inherited["provider"], "ark");
        assert_eq!(inherited["model"], "doubao-seedream-5-0-pro-260628");
        assert_eq!(inherited["width"], 1536);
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

    #[tokio::test]
    async fn rework_parameters_always_use_the_first_version_seed_and_job_input() {
        let assets = Arc::new(FakeAssets::default());
        let reviews = Arc::new(FakeReviews::default());
        let events = Arc::new(FakeEvents::default());
        let svc = ReviewService::new(assets.clone(), reviews, events);
        let project_id = ProjectId::new();
        let slot_id = SlotId::new();
        let mut first = Asset::new(
            AssetId::new(),
            project_id,
            Some(slot_id),
            AssetKind::Image,
            "v1",
            "v1.png",
            1,
        )
        .unwrap();
        first.created_at = 1;
        let mut second = Asset::new(
            AssetId::new(),
            project_id,
            Some(slot_id),
            AssetKind::Image,
            "v2",
            "v2.png",
            1,
        )
        .unwrap();
        second.created_at = 2;
        for version in [&first, &second] {
            AssetRepo::insert(&*assets, version).unwrap();
        }
        for (asset, seed) in [(&first, "111"), (&second, "222")] {
            AssetRepo::add_label(
                &*assets,
                &asset.id,
                &AssetLabel::new("seed", seed, "system").unwrap(),
            )
            .unwrap();
        }
        let (_, note) = svc
            .review_with_parameters_async(
                second.id,
                ReviewAction::Rework,
                "只改宽度",
                Some(serde_json::json!({"width": 1920})),
            )
            .await
            .unwrap();
        let parameters = note.parameters.unwrap();
        assert_eq!(parameters["seed"], 111, "V2 不能把当前版本种子当首版");
        assert_eq!(parameters["width"], 1920);
    }

    #[tokio::test]
    async fn rework_job_uses_reviewed_image_as_edit_base_and_note_as_prompt() {
        let assets = Arc::new(FakeAssets::default());
        let reviews = Arc::new(FakeReviews::default());
        let events = Arc::new(FakeEvents::default());
        let jobs = Arc::new(FakeJobs::default());
        let svc = ReviewService::new(assets.clone(), reviews, events.clone())
            .with_job_service(Arc::new(JobService::new(jobs.clone(), events.clone())));
        let asset = Asset::new(
            AssetId::new(),
            ProjectId::new(),
            None,
            AssetKind::Image,
            "imported",
            "imported.png",
            1,
        )
        .unwrap();
        AssetRepo::insert(&*assets, &asset).unwrap();

        svc.review_with_parameters_async(
            asset.id,
            ReviewAction::Rework,
            "把背景换成海边",
            Some(serde_json::json!({"provider": "ark", "model": "seedream"})),
        )
        .await
        .unwrap();

        let rows = jobs.rows.lock().unwrap();
        assert_eq!(rows.len(), 1);
        let input = &rows[0].input;
        assert_eq!(rows[0].kind, JobKind::Image);
        assert_eq!(input["asset_id"], asset.id.to_string());
        assert_eq!(input["revision_asset_id"], asset.id.to_string());
        assert_eq!(input["prompt"], "把背景换成海边");
        assert_eq!(input["provider"], "ark");
    }

    #[tokio::test]
    async fn rework_job_recovers_prompt_from_source_generation_when_ai_omits_it() {
        let assets = Arc::new(FakeAssets::default());
        let reviews = Arc::new(FakeReviews::default());
        let events = Arc::new(FakeEvents::default());
        let jobs = Arc::new(FakeJobs::default());
        let svc = ReviewService::new(assets.clone(), reviews, events.clone())
            .with_job_service(Arc::new(JobService::new(jobs.clone(), events.clone())));
        let project_id = ProjectId::new();
        let mut asset = Asset::new(
            AssetId::new(),
            project_id,
            None,
            AssetKind::Image,
            "h",
            "a.png",
            1,
        )
        .unwrap();
        let source = Job::new(
            JobId::new(),
            project_id,
            JobKind::Image,
            serde_json::json!({"prompt": "红裙女孩站在海边", "asset_id": AssetId::new().to_string()}),
        )
        .unwrap();
        asset.created_at = 10;
        AssetRepo::insert(&*assets, &asset).unwrap();
        JobRepo::insert(&*jobs, &source).unwrap();
        AssetRepo::add_label(
            &*assets,
            &asset.id,
            &AssetLabel::new("job_id", source.id.to_string(), "system").unwrap(),
        )
        .unwrap();

        svc.review_with_parameters_async(
            asset.id,
            ReviewAction::Rework,
            "",
            Some(serde_json::json!({"width": 1280})),
        )
        .await
        .unwrap();

        let rows = jobs.rows.lock().unwrap();
        let revised = rows
            .iter()
            .find(|job| job.id != source.id)
            .expect("应创建修改作业");
        assert_eq!(revised.input["prompt"], "红裙女孩站在海边");
        assert_eq!(revised.input["asset_id"], asset.id.to_string());
        assert_eq!(revised.input["width"], 1280);
    }

    #[tokio::test]
    async fn rework_job_without_prompt_or_note_is_rejected_before_review_changes() {
        let assets = Arc::new(FakeAssets::default());
        let reviews = Arc::new(FakeReviews::default());
        let events = Arc::new(FakeEvents::default());
        let jobs = Arc::new(FakeJobs::default());
        let svc = ReviewService::new(assets.clone(), reviews, events.clone())
            .with_job_service(Arc::new(JobService::new(jobs.clone(), events.clone())));
        let asset = Asset::new(
            AssetId::new(),
            ProjectId::new(),
            None,
            AssetKind::Image,
            "imported",
            "imported.png",
            1,
        )
        .unwrap();
        AssetRepo::insert(&*assets, &asset).unwrap();

        let error = svc
            .review_with_parameters_async(
                asset.id,
                ReviewAction::Rework,
                "",
                Some(serde_json::json!({"provider": "ark", "model": "seedream"})),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("修改要求或提示词"), "{error}");
        assert!(jobs.rows.lock().unwrap().is_empty());
        assert_eq!(
            AssetRepo::get(&*assets, &asset.id)
                .unwrap()
                .unwrap()
                .review_state,
            ReviewState::Pending
        );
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
