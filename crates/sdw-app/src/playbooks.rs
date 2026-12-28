//! 开源生产配方目录：元数据、镜头语法、时长/对白预算、阶段和验收门禁。
//!
//! 配置来自 `config/production-playbooks.yaml`，在服务启动时和 `BuiltinLibrary`
//! 一起校验；Agent 通过只读工具查询，内置工作流也通过 `workflow_id` 与配方互相对应。

use std::collections::BTreeSet;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

const EMBEDDED_PRODUCTION_PLAYBOOKS: &str =
    include_str!("../../../config/production-playbooks.yaml");

const KNOWN_CLASSIFICATIONS: &[&str] = &[
    "live_action",
    "ai_video",
    "avatar",
    "cg_3d",
    "code_render",
    "screen_capture",
    "still_motion",
    "static_hold",
    "anim_2d",
    "stop_motion",
    "film_footage",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProductionCatalog {
    pub version: u32,
    #[serde(default)]
    pub sources: Vec<ProductionSource>,
    #[serde(default)]
    pub camera_grammar: CameraGrammar,
    #[serde(default)]
    pub pacing_defaults: PacingBudget,
    #[serde(default)]
    pub playbooks: Vec<ProductionPlaybook>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductionSource {
    pub id: String,
    pub repo: String,
    pub commit: String,
    pub license: String,
    pub license_scope: String,
    pub checked_at: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CameraGrammar {
    #[serde(default)]
    pub shot_scales: Vec<ShotScale>,
    #[serde(default)]
    pub rules: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShotScale {
    pub id: String,
    pub name: String,
    pub min_lens_mm: u32,
    pub max_lens_mm: u32,
    pub best_for: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PacingBudget {
    #[serde(default)]
    pub hook_seconds: Option<f64>,
    #[serde(default)]
    pub subtitle_safe_bottom_pct: Option<f64>,
    #[serde(default)]
    pub zh_chars_per_sec_min: Option<f64>,
    #[serde(default)]
    pub zh_chars_per_sec_max: Option<f64>,
    #[serde(default)]
    pub en_words_per_sec_min: Option<f64>,
    #[serde(default)]
    pub en_words_per_sec_max: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProductionPlaybook {
    pub id: String,
    pub title: String,
    pub category: String,
    #[serde(default)]
    pub source_ids: Vec<String>,
    pub summary: String,
    pub target: PlaybookTarget,
    #[serde(default)]
    pub pacing: PacingBudget,
    #[serde(default)]
    pub beats: Vec<PlaybookBeat>,
    #[serde(default)]
    pub stages: Vec<PlaybookStage>,
    #[serde(default)]
    pub routes: Vec<RemakeRoute>,
    #[serde(default)]
    pub quality_gates: Vec<String>,
    #[serde(default)]
    pub workflow_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaybookTarget {
    #[serde(default)]
    pub aspect_ratios: Vec<String>,
    pub duration_s: DurationBudget,
    #[serde(default)]
    pub exact_duration_s: Option<f64>,
    pub shot_duration_s: ShotDurationBudget,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DurationBudget {
    pub min_s: f64,
    pub max_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShotDurationBudget {
    pub min_s: f64,
    pub prefer_s: f64,
    pub max_s: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybookBeat {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub duration_s: Option<u64>,
    pub goal: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybookStage {
    pub id: String,
    pub title: String,
    pub goal: String,
    #[serde(default)]
    pub deliverables: Vec<String>,
    #[serde(default)]
    pub rules: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemakeRoute {
    pub classification: String,
    pub method: String,
    pub summary: String,
    #[serde(default)]
    pub verify: Vec<String>,
}

static PRODUCTION_CATALOG: OnceLock<ProductionCatalog> = OnceLock::new();

/// 解析并校验编译进二进制的生产配方目录；`BuiltinLibrary::load` 会先调用它，
/// 让配置错误在服务启动阶段暴露，而不是到点击运行时才失败。
pub fn parse_embedded_catalog() -> Result<ProductionCatalog, String> {
    let catalog: ProductionCatalog = serde_yaml::from_str(EMBEDDED_PRODUCTION_PLAYBOOKS)
        .map_err(|error| format!("生产配方配置解析失败: {error}"))?;
    catalog.validate()?;
    Ok(catalog)
}

pub fn production_catalog() -> &'static ProductionCatalog {
    PRODUCTION_CATALOG.get_or_init(|| {
        parse_embedded_catalog().expect("config/production-playbooks.yaml 必须是合法的生产配方")
    })
}

pub fn production_playbook(id: &str) -> Option<&'static ProductionPlaybook> {
    let id = id.trim();
    production_catalog()
        .playbooks
        .iter()
        .find(|playbook| playbook.id.eq_ignore_ascii_case(id))
}

impl ProductionCatalog {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("不支持的生产配方版本 {}", self.version));
        }
        if self.sources.is_empty() {
            return Err("生产配方缺少 sources".into());
        }
        let mut source_ids = BTreeSet::new();
        for source in &self.sources {
            require_non_empty(&source.id, "source.id")?;
            require_non_empty(&source.repo, &format!("source.{}", source.id))?;
            if !source.repo.starts_with("https://") {
                return Err(format!("来源 {} 的 repo 必须是 https 地址", source.id));
            }
            require_non_empty(&source.commit, &format!("source.{}.commit", source.id))?;
            require_non_empty(&source.license, &format!("source.{}.license", source.id))?;
            require_non_empty(
                &source.license_scope,
                &format!("source.{}.license_scope", source.id),
            )?;
            validate_date(&source.checked_at)
                .map_err(|error| format!("来源 {}: {error}", source.id))?;
            if !source_ids.insert(source.id.as_str()) {
                return Err(format!("重复来源 id: {}", source.id));
            }
        }
        validate_pacing(&self.pacing_defaults, "pacing_defaults")?;

        let mut scale_ids = BTreeSet::new();
        for shot_scale in &self.camera_grammar.shot_scales {
            require_non_empty(&shot_scale.id, "camera_grammar.shot_scales.id")?;
            require_non_empty(&shot_scale.name, &format!("景别 {}", shot_scale.id))?;
            require_non_empty(&shot_scale.best_for, &format!("景别 {}", shot_scale.id))?;
            if !scale_ids.insert(shot_scale.id.as_str()) {
                return Err(format!("重复景别 id: {}", shot_scale.id));
            }
            if shot_scale.min_lens_mm == 0 || shot_scale.min_lens_mm > shot_scale.max_lens_mm {
                return Err(format!("景别 {} 的焦段范围不合法", shot_scale.id));
            }
        }

        if self.playbooks.is_empty() {
            return Err("生产配方至少需要一条 playbook".into());
        }
        let mut playbook_ids = BTreeSet::new();
        let mut workflow_ids = BTreeSet::new();
        for playbook in &self.playbooks {
            require_non_empty(&playbook.id, "playbook.id")?;
            require_non_empty(&playbook.title, &format!("playbook.{}", playbook.id))?;
            require_non_empty(&playbook.category, &format!("playbook.{}", playbook.id))?;
            require_non_empty(&playbook.summary, &format!("playbook.{}", playbook.id))?;
            if !playbook_ids.insert(playbook.id.as_str()) {
                return Err(format!("重复生产配方 id: {}", playbook.id));
            }
            if playbook.source_ids.is_empty() {
                return Err(format!("配方 {} 缺少 source_ids", playbook.id));
            }
            for source_id in &playbook.source_ids {
                if !source_ids.contains(source_id.as_str()) {
                    return Err(format!(
                        "配方 {} 引用了不存在的来源 {source_id}",
                        playbook.id
                    ));
                }
            }
            validate_target(playbook)?;
            validate_pacing(&playbook.pacing, &format!("配方 {}.pacing", playbook.id))?;
            validate_beats(playbook)?;
            validate_stages(playbook)?;
            validate_routes(playbook)?;
            if playbook.quality_gates.is_empty() {
                return Err(format!("配方 {} 缺少 quality_gates", playbook.id));
            }
            if playbook
                .quality_gates
                .iter()
                .any(|gate| gate.trim().is_empty())
            {
                return Err(format!("配方 {} 存在空验收项", playbook.id));
            }
            if let Some(workflow_id) = &playbook.workflow_id {
                let workflow_id =
                    workflow_id
                        .parse::<sdw_domain::ids::WorkflowId>()
                        .map_err(|error| {
                            format!("配方 {} 的 workflow_id 不合法: {error}", playbook.id)
                        })?;
                if !workflow_ids.insert(workflow_id) {
                    return Err(format!(
                        "配方 {} 重复绑定内置工作流 {workflow_id}",
                        playbook.id
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn find(&self, id: &str) -> Option<&ProductionPlaybook> {
        let id = id.trim();
        self.playbooks
            .iter()
            .find(|playbook| playbook.id.eq_ignore_ascii_case(id))
    }
}

fn validate_target(playbook: &ProductionPlaybook) -> Result<(), String> {
    let target = &playbook.target;
    if target.aspect_ratios.is_empty() {
        return Err(format!("配方 {} 缺少画幅", playbook.id));
    }
    for ratio in &target.aspect_ratios {
        if !valid_aspect_ratio(ratio) {
            return Err(format!("配方 {} 的画幅不合法: {ratio}", playbook.id));
        }
    }
    if !target.duration_s.min_s.is_finite()
        || !target.duration_s.max_s.is_finite()
        || target.duration_s.min_s <= 0.0
        || target.duration_s.max_s < target.duration_s.min_s
    {
        return Err(format!("配方 {} 的总时长范围不合法", playbook.id));
    }
    if let Some(exact) = target.exact_duration_s {
        if !exact.is_finite() || exact <= 0.0 {
            return Err(format!("配方 {} 的精确时长不合法", playbook.id));
        }
        if exact < target.duration_s.min_s || exact > target.duration_s.max_s {
            return Err(format!("配方 {} 的精确时长不在总时长范围内", playbook.id));
        }
    }
    let shot = &target.shot_duration_s;
    if !shot.min_s.is_finite()
        || !shot.prefer_s.is_finite()
        || !shot.max_s.is_finite()
        || shot.min_s <= 0.0
        || shot.max_s < shot.min_s
        || shot.prefer_s < shot.min_s
        || shot.prefer_s > shot.max_s
    {
        return Err(format!("配方 {} 的单镜时长范围不合法", playbook.id));
    }
    Ok(())
}

fn validate_pacing(pacing: &PacingBudget, field: &str) -> Result<(), String> {
    if let Some(hook) = pacing.hook_seconds {
        if !hook.is_finite() || hook <= 0.0 {
            return Err(format!("{field}.hook_seconds 必须大于 0"));
        }
    }
    if let Some(safe) = pacing.subtitle_safe_bottom_pct {
        if !safe.is_finite() || !(1.0..50.0).contains(&safe) {
            return Err(format!("{field}.subtitle_safe_bottom_pct 必须在 1–50"));
        }
    }
    validate_rate(
        pacing.zh_chars_per_sec_min,
        pacing.zh_chars_per_sec_max,
        &format!("{field}.zh_chars_per_sec"),
    )?;
    validate_rate(
        pacing.en_words_per_sec_min,
        pacing.en_words_per_sec_max,
        &format!("{field}.en_words_per_sec"),
    )?;
    Ok(())
}

fn validate_rate(min: Option<f64>, max: Option<f64>, field: &str) -> Result<(), String> {
    if let Some(value) = min {
        if !value.is_finite() || value <= 0.0 {
            return Err(format!("{field}_min 必须大于 0"));
        }
    }
    if let Some(value) = max {
        if !value.is_finite() || value <= 0.0 {
            return Err(format!("{field}_max 必须大于 0"));
        }
    }
    if let (Some(min), Some(max)) = (min, max) {
        if max < min {
            return Err(format!("{field}_max 不能小于 {field}_min"));
        }
    }
    Ok(())
}

fn validate_beats(playbook: &ProductionPlaybook) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    let mut total = 0u64;
    let mut fixed = 0usize;
    for beat in &playbook.beats {
        require_non_empty(&beat.id, &format!("配方 {} 的 beat.id", playbook.id))?;
        require_non_empty(&beat.title, &format!("配方 {} 的 beat.title", playbook.id))?;
        require_non_empty(&beat.goal, &format!("配方 {} 的 beat.goal", playbook.id))?;
        if !ids.insert(beat.id.as_str()) {
            return Err(format!(
                "配方 {} 存在重复 beat id: {}",
                playbook.id, beat.id
            ));
        }
        if let Some(duration) = beat.duration_s {
            if duration == 0 {
                return Err(format!(
                    "配方 {} 的 beat {} 时长不能为 0",
                    playbook.id, beat.id
                ));
            }
            total += duration;
            fixed += 1;
        }
    }
    if let Some(exact) = playbook.target.exact_duration_s {
        if fixed == playbook.beats.len() && (total as f64 - exact).abs() > 0.05 {
            return Err(format!(
                "配方 {} 的固定 beat 总时长 {total}s 与精确时长 {exact}s 不一致",
                playbook.id
            ));
        }
    }
    Ok(())
}

fn validate_stages(playbook: &ProductionPlaybook) -> Result<(), String> {
    if playbook.stages.is_empty() {
        return Err(format!("配方 {} 缺少制作阶段", playbook.id));
    }
    let mut ids = BTreeSet::new();
    for stage in &playbook.stages {
        require_non_empty(&stage.id, &format!("配方 {} 的 stage.id", playbook.id))?;
        require_non_empty(
            &stage.title,
            &format!("配方 {} 的 stage.title", playbook.id),
        )?;
        require_non_empty(&stage.goal, &format!("配方 {} 的 stage.goal", playbook.id))?;
        if !ids.insert(stage.id.as_str()) {
            return Err(format!(
                "配方 {} 存在重复 stage id: {}",
                playbook.id, stage.id
            ));
        }
        if stage.rules.iter().any(|rule| rule.trim().is_empty()) {
            return Err(format!(
                "配方 {} 的 stage {} 存在空规则",
                playbook.id, stage.id
            ));
        }
    }
    Ok(())
}

fn validate_routes(playbook: &ProductionPlaybook) -> Result<(), String> {
    let mut classifications = BTreeSet::new();
    for route in &playbook.routes {
        if !KNOWN_CLASSIFICATIONS.contains(&route.classification.as_str()) {
            return Err(format!(
                "配方 {} 引用了未知分类 {}",
                playbook.id, route.classification
            ));
        }
        if !classifications.insert(route.classification.as_str()) {
            return Err(format!(
                "配方 {} 重复定义分类 {}",
                playbook.id, route.classification
            ));
        }
        require_non_empty(
            &route.method,
            &format!(
                "配方 {} 分类 {} 的 method",
                playbook.id, route.classification
            ),
        )?;
        require_non_empty(
            &route.summary,
            &format!(
                "配方 {} 分类 {} 的 summary",
                playbook.id, route.classification
            ),
        )?;
        if route.verify.iter().any(|item| item.trim().is_empty()) {
            return Err(format!(
                "配方 {} 分类 {} 存在空 verify 项",
                playbook.id, route.classification
            ));
        }
    }
    Ok(())
}

fn valid_aspect_ratio(value: &str) -> bool {
    let Some((left, right)) = value.trim().split_once(':') else {
        return false;
    };
    let Ok(width) = left.trim().parse::<u32>() else {
        return false;
    };
    let Ok(height) = right.trim().parse::<u32>() else {
        return false;
    };
    width > 0 && height > 0 && width <= 300 && height <= 300
}

fn validate_date(value: &str) -> Result<(), String> {
    let bytes = value.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
    {
        return Err(format!("checked_at 应为 YYYY-MM-DD（当前 {value}）"));
    }
    Ok(())
}

fn require_non_empty(value: &str, field: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{field} 不能为空"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalog_parses_with_traceable_sources() {
        let catalog = parse_embedded_catalog().unwrap();
        assert_eq!(catalog.version, 1);
        assert!(catalog.playbooks.len() >= 7);
        for source in &catalog.sources {
            assert!(source.repo.starts_with("https://"));
            assert!(!source.commit.is_empty());
            assert_eq!(source.license, "Apache-2.0");
            assert!(!source.license_scope.trim().is_empty());
        }
        let opentv = catalog
            .sources
            .iter()
            .find(|source| source.id == "opentv")
            .unwrap();
        assert!(opentv.license_scope.contains("第三方模板"));
        assert!(opentv.license_scope.contains("不随 Apache-2.0 授权"));
        let rea = catalog.find("reverse-engineer-remake").unwrap();
        assert_eq!(rea.routes.len(), 11);
        assert!(rea.stages.iter().any(|stage| stage.id == "remake_plan"));
    }

    #[test]
    fn fixed_budget_playbooks_match_exact_duration() {
        let catalog = parse_embedded_catalog().unwrap();
        let commerce = catalog.find("commerce-ugc-15s").unwrap();
        assert_eq!(commerce.target.exact_duration_s, Some(15.0));
        let total: u64 = commerce
            .beats
            .iter()
            .filter_map(|beat| beat.duration_s)
            .sum();
        assert_eq!(total, 15);
        let romance = catalog.find("romance-reaction-pacing").unwrap();
        let total: u64 = romance
            .beats
            .iter()
            .filter_map(|beat| beat.duration_s)
            .sum();
        assert_eq!(total, 15);
    }

    #[test]
    fn invalid_duration_and_unknown_routes_are_rejected() {
        let mut catalog = parse_embedded_catalog().unwrap();
        let commerce = catalog
            .playbooks
            .iter_mut()
            .find(|playbook| playbook.id == "commerce-ugc-15s")
            .unwrap();
        commerce.beats[0].duration_s = Some(4);
        assert!(catalog.validate().is_err());

        let mut catalog = parse_embedded_catalog().unwrap();
        let reverse = catalog
            .playbooks
            .iter_mut()
            .find(|playbook| playbook.id == "reverse-engineer-remake")
            .unwrap();
        reverse.routes[0].classification = "made_up".into();
        assert!(catalog.validate().is_err());

        let mut catalog = parse_embedded_catalog().unwrap();
        let storyboard = catalog
            .playbooks
            .iter_mut()
            .find(|playbook| playbook.id == "storyboard-runtime-audit")
            .unwrap();
        storyboard.workflow_id = Some("01900000-0000-7000-8000-000000000104".into());
        assert!(catalog.validate().is_err());
    }

    #[test]
    fn pacing_defaults_match_open_source_production_observations() {
        let catalog = parse_embedded_catalog().unwrap();
        let pacing = &catalog.pacing_defaults;
        assert_eq!(pacing.zh_chars_per_sec_min, Some(3.5));
        assert_eq!(pacing.zh_chars_per_sec_max, Some(4.5));
        assert_eq!(pacing.en_words_per_sec_min, Some(2.2));
        assert_eq!(pacing.en_words_per_sec_max, Some(2.8));
        assert_eq!(pacing.subtitle_safe_bottom_pct, Some(22.5));
    }
}
