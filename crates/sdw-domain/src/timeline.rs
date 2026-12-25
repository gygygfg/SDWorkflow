//! 时间轴文档。v2 先做单工程单时间轴的最小模型，后续再加分支/多版本。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::AssetId;

pub const MAX_TRACKS: usize = 32;
pub const MAX_CLIPS: usize = 2000;
pub const MAX_TIMELINE_MS: u64 = 12 * 60 * 60 * 1000;
pub const MAX_SUBTITLE_CHARS: usize = 2000;
pub const MIN_CLIP_SPEED: f64 = 0.1;
pub const MAX_CLIP_SPEED: f64 = 8.0;
pub const MAX_CLIP_VOLUME: f64 = 2.0;

fn default_true() -> bool {
    true
}

fn default_speed() -> f64 {
    1.0
}

fn default_volume() -> f64 {
    1.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum TrackKind {
    Video,
    Audio,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum TransitionKind {
    Cut,
    Fade,
    Dissolve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum EffectKind {
    Fade,
    WhipPan,
    FreezeZoom,
    TitlePop,
}

impl EffectKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fade => "fade",
            Self::WhipPan => "whip_pan",
            Self::FreezeZoom => "freeze_zoom",
            Self::TitlePop => "title_pop",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "fade" => Some(Self::Fade),
            "whip_pan" => Some(Self::WhipPan),
            "freeze_zoom" => Some(Self::FreezeZoom),
            "title_pop" => Some(Self::TitlePop),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ClipEffect {
    pub kind: EffectKind,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<String>,
    #[serde(
        default = "empty_json_object",
        skip_serializing_if = "is_empty_json_object"
    )]
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub params: serde_json::Value,
}

fn is_empty_json_object(value: &serde_json::Value) -> bool {
    value.as_object().is_some_and(serde_json::Map::is_empty)
}

fn empty_json_object() -> serde_json::Value {
    serde_json::Value::Object(serde_json::Map::new())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Transition {
    pub kind: TransitionKind,
    pub duration_ms: u64,
}

/// 叠加轨（第二条及以后的视频轨）的画面变换。
///
/// `x` / `y` 是叠加画面中心相对画布中心的偏移，单位是画布宽/高（-1..=1）；
/// `scale` 是叠加画面宽度占画布宽度的比例（0.05..=1）；`opacity` 是 0..=1。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ClipTransform {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default = "default_scale")]
    pub scale: f64,
    #[serde(default = "default_scale")]
    pub opacity: f64,
}

fn default_scale() -> f64 {
    1.0
}

impl Default for ClipTransform {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
            opacity: 1.0,
        }
    }
}

impl ClipTransform {
    fn validate(&self) -> Result<(), DomainError> {
        if !self.x.is_finite() || !(-1.0..=1.0).contains(&self.x) {
            return Err(DomainError::validation("叠加画面 x 必须在 -1..=1"));
        }
        if !self.y.is_finite() || !(-1.0..=1.0).contains(&self.y) {
            return Err(DomainError::validation("叠加画面 y 必须在 -1..=1"));
        }
        if !self.scale.is_finite() || !(0.05..=1.0).contains(&self.scale) {
            return Err(DomainError::validation("叠加画面 scale 必须在 0.05..=1"));
        }
        if !self.opacity.is_finite() || !(0.0..=1.0).contains(&self.opacity) {
            return Err(DomainError::validation("叠加画面 opacity 必须在 0..=1"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TimelineClip {
    pub id: String,
    #[serde(default)]
    pub asset_id: Option<AssetId>,
    pub start_ms: u64,
    pub duration_ms: u64,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub transition: Option<Transition>,
    /// 字幕文本（`TrackKind::Text` 轨道）；视频/音频片段忽略。
    #[serde(default)]
    pub text: String,
    /// 叠加轨画面的位置/缩放/不透明度；主轨忽略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<ClipTransform>,
    /// 程序化画面特效；只由内置 renderer 执行，不调用模型。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<ClipEffect>,
    /// 关闭后保留在时间轴上，但预览和导出会跳过。
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// 播放倍速；`duration_ms` 是时间轴上的显示时长。
    #[serde(default = "default_speed")]
    pub speed: f64,
    /// 音频增益，1.0 为原始音量。
    #[serde(default = "default_volume")]
    pub volume: f64,
    #[serde(default)]
    pub fade_in_ms: u64,
    #[serde(default)]
    pub fade_out_ms: u64,
    /// 素材入点（毫秒），修剪左边缘/分割时递进。
    #[serde(default)]
    pub source_in_ms: u64,
}

impl TimelineClip {
    pub fn end_ms(&self) -> u64 {
        self.start_ms.saturating_add(self.duration_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TimelineTrack {
    pub id: String,
    pub kind: TrackKind,
    #[serde(default)]
    pub clips: Vec<TimelineClip>,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TimelineDoc {
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub tracks: Vec<TimelineTrack>,
}

impl Default for TimelineDoc {
    fn default() -> Self {
        Self::empty()
    }
}

impl TimelineDoc {
    pub fn empty() -> Self {
        Self {
            fps: 30,
            width: 1920,
            height: 1080,
            tracks: vec![TimelineTrack {
                id: "v1".into(),
                kind: TrackKind::Video,
                clips: Vec::new(),
                muted: false,
                locked: false,
                hidden: false,
            }],
        }
    }

    pub fn validate(&self) -> Result<(), DomainError> {
        if !(1..=120).contains(&self.fps) {
            return Err(DomainError::validation("fps 必须在 1..=120"));
        }
        if !(1..=8192).contains(&self.width) || !(1..=8192).contains(&self.height) {
            return Err(DomainError::validation("画布尺寸必须在 1..=8192"));
        }
        if self.tracks.len() > MAX_TRACKS {
            return Err(DomainError::validation(format!(
                "轨道不能超过 {MAX_TRACKS} 条"
            )));
        }

        let mut track_ids = std::collections::HashSet::new();
        let mut clip_ids = std::collections::HashSet::new();
        let mut clip_count = 0usize;

        for track in &self.tracks {
            if track.id.trim().is_empty() {
                return Err(DomainError::validation("轨道 id 不能为空"));
            }
            if !track_ids.insert(track.id.as_str()) {
                return Err(DomainError::conflict(format!("重复轨道 id: {}", track.id)));
            }

            let mut intervals: Vec<(u64, u64)> = Vec::new();
            for clip in &track.clips {
                clip_count += 1;
                if clip.id.trim().is_empty() {
                    return Err(DomainError::validation("片段 id 不能为空"));
                }
                if !clip_ids.insert(clip.id.as_str()) {
                    return Err(DomainError::conflict(format!("重复片段 id: {}", clip.id)));
                }
                if clip.duration_ms == 0 {
                    return Err(DomainError::validation("片段时长必须大于 0"));
                }
                if clip.end_ms() > MAX_TIMELINE_MS {
                    return Err(DomainError::validation(format!(
                        "片段超出最大时间轴 {MAX_TIMELINE_MS}ms"
                    )));
                }
                if let Some(transition) = &clip.transition {
                    if transition.duration_ms > clip.duration_ms {
                        return Err(DomainError::validation("转场时长不能超过片段时长"));
                    }
                }
                if let Some(transform) = &clip.transform {
                    transform.validate()?;
                }
                if let Some(effect) = &clip.effect {
                    if effect.duration_ms == 0 || effect.duration_ms > clip.duration_ms {
                        return Err(DomainError::validation(
                            "特效时长必须大于 0 且不能超过片段时长",
                        ));
                    }
                    if let Some(template_id) = &effect.template_id {
                        validate_effect_template_id(template_id)?;
                    }
                    validate_effect_params(effect.kind.as_str(), &effect.params)?;
                }
                if !clip.speed.is_finite()
                    || !(MIN_CLIP_SPEED..=MAX_CLIP_SPEED).contains(&clip.speed)
                {
                    return Err(DomainError::validation(format!(
                        "片段速度必须在 {MIN_CLIP_SPEED}..={MAX_CLIP_SPEED}"
                    )));
                }
                if !clip.volume.is_finite() || !(0.0..=MAX_CLIP_VOLUME).contains(&clip.volume) {
                    return Err(DomainError::validation(format!(
                        "片段音量必须在 0..={MAX_CLIP_VOLUME}"
                    )));
                }
                if clip.fade_in_ms > clip.duration_ms || clip.fade_out_ms > clip.duration_ms {
                    return Err(DomainError::validation("淡入/淡出时长不能超过片段时长"));
                }
                if clip.source_in_ms > MAX_TIMELINE_MS {
                    return Err(DomainError::validation("素材入点超出上限"));
                }
                if clip.text.chars().count() > MAX_SUBTITLE_CHARS {
                    return Err(DomainError::validation(format!(
                        "字幕不能超过 {MAX_SUBTITLE_CHARS} 字"
                    )));
                }
                intervals.push((clip.start_ms, clip.end_ms()));
            }

            intervals.sort();
            for pair in intervals.windows(2) {
                if pair[1].0 < pair[0].1 {
                    return Err(DomainError::conflict(format!(
                        "轨道 {} 上的片段重叠",
                        track.id
                    )));
                }
            }
        }

        if clip_count > MAX_CLIPS {
            return Err(DomainError::validation(format!(
                "片段不能超过 {MAX_CLIPS} 个"
            )));
        }
        Ok(())
    }

    /// 把素材追加到第一条视频轨道末尾。返回新片段 id。
    pub fn append_asset(
        &mut self,
        asset_id: AssetId,
        label: impl Into<String>,
        duration_ms: u64,
    ) -> Result<String, DomainError> {
        if duration_ms == 0 {
            return Err(DomainError::validation("片段时长必须大于 0"));
        }
        let track = match self
            .tracks
            .iter_mut()
            .find(|track| track.kind == TrackKind::Video)
        {
            Some(track) => track,
            None => {
                self.tracks.push(TimelineTrack {
                    id: "v1".into(),
                    kind: TrackKind::Video,
                    clips: Vec::new(),
                    muted: false,
                    locked: false,
                    hidden: false,
                });
                self.tracks.last_mut().expect("just pushed")
            }
        };
        let start = track
            .clips
            .iter()
            .map(TimelineClip::end_ms)
            .max()
            .unwrap_or(0);
        let id = format!("clip_{}", uuid::Uuid::now_v7());
        track.clips.push(TimelineClip {
            id: id.clone(),
            asset_id: Some(asset_id),
            start_ms: start,
            duration_ms,
            label: label.into(),
            transition: None,
            text: String::new(),
            transform: None,
            effect: None,
            enabled: true,
            speed: 1.0,
            volume: 1.0,
            fade_in_ms: 0,
            fade_out_ms: 0,
            source_in_ms: 0,
        });
        self.validate()?;
        Ok(id)
    }

    pub fn remove_clip(&mut self, clip_id: &str) -> Result<(), DomainError> {
        for track in &mut self.tracks {
            if let Some(index) = track.clips.iter().position(|clip| clip.id == clip_id) {
                track.clips.remove(index);
                return Ok(());
            }
        }
        Err(DomainError::not_found(format!("片段 {clip_id} 不存在")))
    }
}

pub fn validate_effect_template_id(template_id: &str) -> Result<(), DomainError> {
    let id = template_id.trim();
    if id.is_empty() || id.chars().count() > 80 {
        return Err(DomainError::validation(
            "特效模板 id 不能为空且不超过 80 字",
        ));
    }
    if !id
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        return Err(DomainError::validation(
            "特效模板 id 只能包含字母数字、点、下划线和短横线",
        ));
    }
    Ok(())
}

/// 校验程序特效模板和片段特效共用的参数对象。
pub fn validate_effect_params(
    renderer: &str,
    params: &serde_json::Value,
) -> Result<(), DomainError> {
    if EffectKind::parse(renderer).is_none() {
        return Err(DomainError::validation(
            "特效 renderer 只支持 fade / whip_pan / freeze_zoom / title_pop",
        ));
    }
    let Some(object) = params.as_object() else {
        return Err(DomainError::validation("特效模板 params 必须是 JSON 对象"));
    };
    let encoded = serde_json::to_vec(params)
        .map_err(|error| DomainError::validation(format!("特效参数无法编码: {error}")))?;
    if encoded.len() > 32 * 1024 {
        return Err(DomainError::validation("特效参数不能超过 32 KB"));
    }
    validate_effect_value(params, 0)?;
    if let Some(duration) = object.get("duration_ms") {
        let duration = duration
            .as_u64()
            .ok_or_else(|| DomainError::validation("特效参数 duration_ms 必须是整数"))?;
        if duration == 0 || duration > MAX_TIMELINE_MS {
            return Err(DomainError::validation(
                "特效参数 duration_ms 必须在 1 到时间轴最大时长之间",
            ));
        }
    }
    match EffectKind::parse(renderer).expect("已校验 renderer") {
        EffectKind::Fade => {
            for key in ["in", "out"] {
                if let Some(value) = object.get(key) {
                    let valid = value.as_bool().is_some()
                        || matches!(value.as_str(), Some("fade" | "none" | "cut"));
                    if !valid {
                        return Err(DomainError::validation(format!(
                            "特效参数 {key} 只能是 true/false 或 fade/none"
                        )));
                    }
                }
            }
        }
        EffectKind::WhipPan => {
            if let Some(value) = object.get("direction") {
                if !matches!(value.as_str(), Some("left_to_right" | "right_to_left")) {
                    return Err(DomainError::validation(
                        "特效参数 direction 只能是 left_to_right 或 right_to_left",
                    ));
                }
            }
            validate_effect_number(object, "blur_px", 0.0, 128.0)?;
        }
        EffectKind::FreezeZoom => {
            if let Some(value) = object.get("hold_ms") {
                if value.as_u64().is_none() {
                    return Err(DomainError::validation("特效参数 hold_ms 必须是非负整数"));
                }
            }
            validate_effect_number(object, "zoom", 1.0, 4.0)?;
        }
        EffectKind::TitlePop => {
            validate_effect_number(object, "from_scale", 0.1, 3.0)?;
            validate_effect_number(object, "to_scale", 0.1, 3.0)?;
            validate_effect_number(object, "bounce", 0.0, 1.0)?;
        }
    }
    Ok(())
}

fn validate_effect_number(
    object: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    min: f64,
    max: f64,
) -> Result<(), DomainError> {
    let Some(value) = object.get(key) else {
        return Ok(());
    };
    value
        .as_f64()
        .filter(|number| number.is_finite() && (min..=max).contains(number))
        .ok_or_else(|| {
            DomainError::validation(format!("特效参数 {key} 必须在 {min} 到 {max} 之间"))
        })?;
    Ok(())
}

fn validate_effect_value(value: &serde_json::Value, depth: usize) -> Result<(), DomainError> {
    if depth > 8 {
        return Err(DomainError::validation("特效参数嵌套层级不能超过 8"));
    }
    match value {
        serde_json::Value::Number(number) => {
            if number.as_f64().is_none_or(|value| !value.is_finite()) {
                return Err(DomainError::validation("特效参数数字必须是有限值"));
            }
        }
        serde_json::Value::String(text) if text.len() > 1024 => {
            return Err(DomainError::validation("特效参数字符串不能超过 1024 字节"));
        }
        serde_json::Value::Array(items) => {
            if items.len() > 128 {
                return Err(DomainError::validation("特效参数数组不能超过 128 项"));
            }
            for item in items {
                validate_effect_value(item, depth + 1)?;
            }
        }
        serde_json::Value::Object(object) => {
            if object.len() > 128 {
                return Err(DomainError::validation("特效参数对象不能超过 128 项"));
            }
            for item in object.values() {
                validate_effect_value(item, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn asset() -> AssetId {
        AssetId::from_uuid(Uuid::nil())
    }

    fn test_clip(id: &str, start_ms: u64, duration_ms: u64) -> TimelineClip {
        TimelineClip {
            id: id.into(),
            asset_id: None,
            start_ms,
            duration_ms,
            label: String::new(),
            transition: None,
            text: String::new(),
            transform: None,
            effect: None,
            enabled: true,
            speed: 1.0,
            volume: 1.0,
            fade_in_ms: 0,
            fade_out_ms: 0,
            source_in_ms: 0,
        }
    }

    #[test]
    fn empty_doc_is_valid_and_has_one_video_track() {
        let doc = TimelineDoc::empty();
        doc.validate().unwrap();
        assert_eq!(doc.tracks.len(), 1);
        assert_eq!(doc.tracks[0].kind, TrackKind::Video);
        assert!(doc.tracks[0].clips.is_empty());
    }

    #[test]
    fn append_asset_places_clips_end_to_end() {
        let mut doc = TimelineDoc::empty();
        doc.append_asset(asset(), "a", 1000).unwrap();
        doc.append_asset(asset(), "b", 2000).unwrap();
        let clips = &doc.tracks[0].clips;
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].start_ms, 0);
        assert_eq!(clips[1].start_ms, 1000);
        assert_eq!(clips[1].end_ms(), 3000);
        doc.validate().unwrap();
    }

    #[test]
    fn overlapping_clips_are_rejected() {
        let mut doc = TimelineDoc::empty();
        doc.tracks[0].clips.push(test_clip("a", 0, 1000));
        doc.tracks[0].clips.push(test_clip("b", 500, 1000));
        assert!(doc.validate().is_err());
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let mut doc = TimelineDoc::empty();
        doc.tracks[0].clips.push(test_clip("same", 0, 1000));
        doc.tracks[0].clips.push(test_clip("same", 1000, 1000));
        assert!(doc.validate().is_err());
    }

    #[test]
    fn invalid_canvas_and_zero_duration_are_rejected() {
        let mut doc = TimelineDoc::empty();
        doc.fps = 0;
        assert!(doc.validate().is_err());
        let mut doc = TimelineDoc::empty();
        doc.width = 0;
        assert!(doc.validate().is_err());
        assert!(doc.append_asset(asset(), "x", 0).is_err());
    }

    #[test]
    fn remove_clip_works_and_missing_is_not_found() {
        let mut doc = TimelineDoc::empty();
        let id = doc.append_asset(asset(), "a", 1000).unwrap();
        doc.remove_clip(&id).unwrap();
        assert!(doc.tracks[0].clips.is_empty());
        assert!(doc.remove_clip(&id).is_err());
    }

    #[test]
    fn text_track_subtitles_are_validated() {
        let mut doc = TimelineDoc::empty();
        let mut clip = test_clip("t1", 0, 1000);
        clip.text = "第一行".into();
        doc.tracks.push(TimelineTrack {
            id: "text1".into(),
            kind: TrackKind::Text,
            clips: vec![clip.clone()],
            muted: false,
            locked: false,
            hidden: false,
        });
        doc.validate().unwrap();

        clip.text = "字".repeat(MAX_SUBTITLE_CHARS + 1);
        doc.tracks.last_mut().unwrap().clips[0] = clip;
        assert!(doc.validate().is_err());
    }

    #[test]
    fn overlay_transform_is_validated() {
        let mut doc = TimelineDoc::empty();
        let mut overlay = test_clip("ov", 0, 1000);
        overlay.transform = Some(ClipTransform {
            x: 0.5,
            y: -0.5,
            scale: 0.4,
            opacity: 0.8,
        });
        doc.tracks.push(TimelineTrack {
            id: "v2".into(),
            kind: TrackKind::Video,
            clips: vec![overlay],
            muted: false,
            locked: false,
            hidden: false,
        });
        doc.validate().unwrap();

        let set = |transform: ClipTransform| {
            let mut next = doc.clone();
            next.tracks[1].clips[0].transform = Some(transform);
            next.validate()
        };
        let bad = ClipTransform {
            x: 1.5,
            ..Default::default()
        };
        assert!(set(bad).is_err());
        let bad = ClipTransform {
            scale: 0.0,
            ..Default::default()
        };
        assert!(set(bad).is_err());
        let bad = ClipTransform {
            opacity: 1.5,
            ..Default::default()
        };
        assert!(set(bad).is_err());
        let bad = ClipTransform {
            y: f64::NAN,
            ..Default::default()
        };
        assert!(set(bad).is_err());

        let json = serde_json::to_value(&doc).unwrap();
        let roundtrip: TimelineDoc = serde_json::from_value(json).unwrap();
        assert_eq!(roundtrip, doc);
    }

    #[test]
    fn transition_longer_than_clip_is_rejected() {
        let mut doc = TimelineDoc::empty();
        let mut clip = test_clip("a", 0, 500);
        clip.transition = Some(Transition {
            kind: TransitionKind::Fade,
            duration_ms: 1000,
        });
        doc.tracks[0].clips.push(clip);
        assert!(doc.validate().is_err());
    }

    #[test]
    fn clip_playback_fields_are_validated_and_default_when_missing() {
        let legacy: TimelineDoc = serde_json::from_value(serde_json::json!({
            "fps": 30,
            "width": 1920,
            "height": 1080,
            "tracks": [{
                "id": "v1",
                "kind": "video",
                "clips": [{
                    "id": "c1",
                    "start_ms": 0,
                    "duration_ms": 1000
                }]
            }]
        }))
        .unwrap();
        let clip = &legacy.tracks[0].clips[0];
        assert!(clip.enabled);
        assert_eq!(clip.speed, 1.0);
        assert_eq!(clip.volume, 1.0);
        assert_eq!(clip.fade_in_ms, 0);
        assert_eq!(clip.fade_out_ms, 0);
        assert_eq!(clip.source_in_ms, 0);
        assert!(!legacy.tracks[0].muted);
        assert!(!legacy.tracks[0].locked);
        assert!(!legacy.tracks[0].hidden);
        legacy.validate().unwrap();

        let mut bad = legacy.clone();
        bad.tracks[0].clips[0].speed = 0.0;
        assert!(bad.validate().is_err());
        let mut bad = legacy.clone();
        bad.tracks[0].clips[0].volume = -0.1;
        assert!(bad.validate().is_err());
        let mut bad = legacy;
        bad.tracks[0].clips[0].fade_out_ms = 2000;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn clip_effect_params_are_finite_bounded_and_sized() {
        validate_effect_params(
            "whip_pan",
            &serde_json::json!({
                "direction": "right_to_left",
                "blur_px": 24,
                "duration_ms": 220
            }),
        )
        .unwrap();
        assert!(validate_effect_params("fade", &serde_json::json!([])).is_err());
        assert!(validate_effect_params("fade", &serde_json::json!({"in": "bogus"})).is_err());
        assert!(validate_effect_params("freeze_zoom", &serde_json::json!({"zoom": 9})).is_err());
        assert!(validate_effect_params("title_pop", &serde_json::json!({"bounce": -1})).is_err());
        let mut deep = serde_json::json!(1);
        for _ in 0..10 {
            deep = serde_json::json!({"next": deep});
        }
        assert!(validate_effect_params("fade", &serde_json::json!({"deep": deep})).is_err());
        assert!(validate_effect_params(
            "fade",
            &serde_json::json!({"blob": "x".repeat(33 * 1024)})
        )
        .is_err());

        let mut doc = TimelineDoc::empty();
        let mut clip = test_clip("effect", 0, 1000);
        clip.effect = Some(ClipEffect {
            kind: EffectKind::TitlePop,
            duration_ms: 500,
            template_id: Some("title-pop".into()),
            params: serde_json::json!({
                "from_scale": 0.8,
                "to_scale": 1.1,
                "bounce": 0.08
            }),
        });
        doc.tracks[0].clips.push(clip);
        doc.validate().unwrap();
    }
}
