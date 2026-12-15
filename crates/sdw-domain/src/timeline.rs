//! 时间轴文档。v2 先做单工程单时间轴的最小模型，后续再加分支/多版本。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::AssetId;

pub const MAX_TRACKS: usize = 32;
pub const MAX_CLIPS: usize = 2000;
pub const MAX_TIMELINE_MS: u64 = 12 * 60 * 60 * 1000;
pub const MAX_SUBTITLE_CHARS: usize = 2000;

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

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn asset() -> AssetId {
        AssetId::from_uuid(Uuid::nil())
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
        doc.tracks[0].clips.push(TimelineClip {
            id: "a".into(),
            asset_id: None,
            start_ms: 0,
            duration_ms: 1000,
            label: String::new(),
            transition: None,
            text: String::new(),
            transform: None,
        });
        doc.tracks[0].clips.push(TimelineClip {
            id: "b".into(),
            asset_id: None,
            start_ms: 500,
            duration_ms: 1000,
            label: String::new(),
            transition: None,
            text: String::new(),
            transform: None,
        });
        assert!(doc.validate().is_err());
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let mut doc = TimelineDoc::empty();
        doc.tracks[0].clips.push(TimelineClip {
            id: "same".into(),
            asset_id: None,
            start_ms: 0,
            duration_ms: 1000,
            label: String::new(),
            transition: None,
            text: String::new(),
            transform: None,
        });
        doc.tracks[0].clips.push(TimelineClip {
            id: "same".into(),
            asset_id: None,
            start_ms: 1000,
            duration_ms: 1000,
            label: String::new(),
            transition: None,
            text: String::new(),
            transform: None,
        });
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
        let mut clip = TimelineClip {
            id: "t1".into(),
            asset_id: None,
            start_ms: 0,
            duration_ms: 1000,
            label: String::new(),
            transition: None,
            text: "第一行".into(),
            transform: None,
        };
        doc.tracks.push(TimelineTrack {
            id: "text1".into(),
            kind: TrackKind::Text,
            clips: vec![clip.clone()],
        });
        doc.validate().unwrap();

        clip.text = "字".repeat(MAX_SUBTITLE_CHARS + 1);
        doc.tracks.last_mut().unwrap().clips[0] = clip;
        assert!(doc.validate().is_err());
    }

    #[test]
    fn overlay_transform_is_validated() {
        let mut doc = TimelineDoc::empty();
        doc.tracks.push(TimelineTrack {
            id: "v2".into(),
            kind: TrackKind::Video,
            clips: vec![TimelineClip {
                id: "ov".into(),
                asset_id: None,
                start_ms: 0,
                duration_ms: 1000,
                label: String::new(),
                transition: None,
                text: String::new(),
                transform: Some(ClipTransform {
                    x: 0.5,
                    y: -0.5,
                    scale: 0.4,
                    opacity: 0.8,
                }),
            }],
        });
        doc.validate().unwrap();

        let set = |transform: ClipTransform| {
            let mut next = doc.clone();
            next.tracks[1].clips[0].transform = Some(transform);
            next.validate()
        };
        let mut bad = ClipTransform::default();
        bad.x = 1.5;
        assert!(set(bad).is_err());
        let mut bad = ClipTransform::default();
        bad.scale = 0.0;
        assert!(set(bad).is_err());
        let mut bad = ClipTransform::default();
        bad.opacity = 1.5;
        assert!(set(bad).is_err());
        let mut bad = ClipTransform::default();
        bad.y = f64::NAN;
        assert!(set(bad).is_err());

        let json = serde_json::to_value(&doc).unwrap();
        let roundtrip: TimelineDoc = serde_json::from_value(json).unwrap();
        assert_eq!(roundtrip, doc);
    }

    #[test]
    fn transition_longer_than_clip_is_rejected() {
        let mut doc = TimelineDoc::empty();
        doc.tracks[0].clips.push(TimelineClip {
            id: "a".into(),
            asset_id: None,
            start_ms: 0,
            duration_ms: 500,
            label: String::new(),
            transition: Some(Transition {
                kind: TransitionKind::Fade,
                duration_ms: 1000,
            }),
            text: String::new(),
            transform: None,
        });
        assert!(doc.validate().is_err());
    }
}
