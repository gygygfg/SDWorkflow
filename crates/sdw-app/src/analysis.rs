//! 视频镜头分析：调用本地检测器，把视频切成镜头区间。

use std::sync::Arc;

use sdw_domain::asset::AssetKind;
use sdw_domain::ids::AssetId;

use crate::error::AppError;
use crate::ports::{AssetFileSource, AssetRepo, ShotDetector, ShotMotionEvidence};

pub const MAX_SHOTS: usize = 300;

#[derive(Debug, Clone, PartialEq)]
pub struct VideoShot {
    pub start_s: f64,
    pub end_s: f64,
    pub evidence: Option<ShotMotionEvidence>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoShots {
    pub asset_id: AssetId,
    pub duration_s: f64,
    pub shots: Vec<VideoShot>,
    pub evidence_error: Option<String>,
}

pub struct AnalysisService {
    assets: Arc<dyn AssetRepo>,
    files: Arc<dyn AssetFileSource>,
    detector: Arc<dyn ShotDetector>,
}

impl AnalysisService {
    pub fn new(
        assets: Arc<dyn AssetRepo>,
        files: Arc<dyn AssetFileSource>,
        detector: Arc<dyn ShotDetector>,
    ) -> Self {
        Self {
            assets,
            files,
            detector,
        }
    }

    pub fn shots(&self, asset_id: AssetId) -> Result<VideoShots, AppError> {
        let asset = self
            .assets
            .get(&asset_id)?
            .ok_or_else(|| AppError::not_found(format!("素材 {asset_id} 不存在")))?;
        if asset.kind != AssetKind::Video {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "只有视频素材可以做镜头分析",
            )));
        }
        let file = self.files.read(asset_id)?;
        let extension = asset
            .rel_path
            .rsplit_once('.')
            .map(|(_, ext)| ext)
            .unwrap_or("mp4");
        let detected = self
            .detector
            .detect_with_motion(&file.bytes, extension)
            .map_err(AppError::internal)?;
        if detected.shots.duration_s <= 0.0 || detected.shots.shots.is_empty() {
            return Err(AppError::internal("视频分析没有返回有效时长/镜头"));
        }
        if detected.shots.shots.len() > MAX_SHOTS {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!("检测到超过 {MAX_SHOTS} 个镜头，请先粗剪后再分析"),
            )));
        }
        let mut motion_evidence = detected.motion_evidence.into_iter();
        Ok(VideoShots {
            asset_id,
            duration_s: detected.shots.duration_s,
            shots: detected
                .shots
                .shots
                .into_iter()
                .map(|(start_s, end_s)| VideoShot {
                    start_s,
                    end_s,
                    evidence: motion_evidence.next(),
                })
                .collect(),
            evidence_error: detected.motion_error,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use sdw_domain::asset::Asset;
    use sdw_domain::ids::ProjectId;

    use super::*;
    use crate::ports::{AssetBytes, DetectedShots, RepoResult, ShotMotionEvidence, ShotMotionHint};

    #[derive(Default)]
    struct Assets {
        rows: Mutex<Vec<Asset>>,
    }

    impl AssetRepo for Assets {
        fn insert(&self, asset: &Asset) -> RepoResult<()> {
            self.rows.lock().unwrap().push(asset.clone());
            Ok(())
        }
        fn list_by_project(
            &self,
            _project_id: &ProjectId,
            _limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<Asset>> {
            Ok(self.rows.lock().unwrap().clone())
        }
        fn get(&self, id: &AssetId) -> RepoResult<Option<Asset>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|a| a.id == *id)
                .cloned())
        }
        fn find_by_hash(&self, _project_id: &ProjectId, _hash: &str) -> RepoResult<Option<Asset>> {
            Ok(None)
        }
        fn labels(&self, _asset_id: &AssetId) -> RepoResult<Vec<sdw_domain::asset::AssetLabel>> {
            Ok(Vec::new())
        }
        fn add_label(
            &self,
            _asset_id: &AssetId,
            _label: &sdw_domain::asset::AssetLabel,
        ) -> RepoResult<()> {
            Ok(())
        }
        fn remove_label(
            &self,
            _asset_id: &AssetId,
            _key: &str,
            _value: &str,
            _removed_at: i64,
        ) -> RepoResult<()> {
            Ok(())
        }
        fn set_review_state(
            &self,
            _asset_id: &AssetId,
            _state: sdw_domain::asset::ReviewState,
        ) -> RepoResult<()> {
            Ok(())
        }
    }

    struct Files;

    impl AssetFileSource for Files {
        fn read(&self, _id: AssetId) -> Result<AssetBytes, AppError> {
            Ok(AssetBytes {
                bytes: b"video".to_vec(),
                mime: "video/mp4".into(),
            })
        }
    }

    struct Detector {
        shots: Vec<(f64, f64)>,
        evidence: Vec<ShotMotionEvidence>,
        calls: Mutex<usize>,
    }

    impl ShotDetector for Detector {
        fn detect(&self, _bytes: &[u8], extension: &str) -> Result<DetectedShots, String> {
            assert_eq!(extension, "mp4");
            *self.calls.lock().unwrap() += 1;
            Ok(DetectedShots {
                duration_s: 12.0,
                shots: self.shots.clone(),
            })
        }

        fn analyze_motion(
            &self,
            _bytes: &[u8],
            _extension: &str,
            _shots: &[(f64, f64)],
        ) -> Result<Vec<ShotMotionEvidence>, String> {
            Ok(self.evidence.clone())
        }
    }

    fn asset(kind: AssetKind, project_id: ProjectId) -> Asset {
        Asset::new(
            AssetId::new(),
            project_id,
            None,
            kind,
            "hash",
            "assets/a.mp4",
            5,
        )
        .unwrap()
    }

    fn service(asset: Asset, shots: Vec<(f64, f64)>) -> (AnalysisService, Arc<Detector>) {
        let assets = Arc::new(Assets::default());
        assets.insert(&asset).unwrap();
        let detector = Arc::new(Detector {
            shots,
            evidence: Vec::new(),
            calls: Mutex::new(0),
        });
        (
            AnalysisService::new(assets, Arc::new(Files), detector.clone()),
            detector,
        )
    }

    #[test]
    fn returns_shots_for_video_assets() {
        let asset = asset(AssetKind::Video, ProjectId::new());
        let (service, detector) = service(asset.clone(), vec![(0.0, 4.0), (4.0, 12.0)]);
        let result = service.shots(asset.id).unwrap();
        assert_eq!(result.duration_s, 12.0);
        assert_eq!(result.shots.len(), 2);
        assert_eq!(result.shots[1].end_s, 12.0);
        assert!(result.shots[0].evidence.is_none());
        assert!(result.evidence_error.is_none());
        assert_eq!(*detector.calls.lock().unwrap(), 1);
    }

    #[test]
    fn returns_motion_evidence_when_available() {
        let asset = asset(AssetKind::Video, ProjectId::new());
        let assets = Arc::new(Assets::default());
        assets.insert(&asset).unwrap();
        let detector = Arc::new(Detector {
            shots: vec![(0.0, 4.0)],
            evidence: vec![ShotMotionEvidence {
                start_s: 0.0,
                end_s: 4.0,
                sampled_frames: 16,
                sample_interval_s: 0.25,
                mean_luma: 80.0,
                mean_frame_diff: 0.2,
                changed_pixel_ratio: 0.0,
                freeze_ratio: 1.0,
                global_shift_x_pct_per_s: 0.0,
                global_shift_y_pct_per_s: 0.0,
                motion_hint: ShotMotionHint::Frozen,
            }],
            calls: Mutex::new(0),
        });
        let service = AnalysisService::new(assets, Arc::new(Files), detector);
        let result = service.shots(asset.id).unwrap();
        let evidence = result.shots[0].evidence.as_ref().unwrap();
        assert_eq!(evidence.motion_hint, ShotMotionHint::Frozen);
        assert_eq!(evidence.freeze_ratio, 1.0);
    }

    #[test]
    fn rejects_non_video_and_missing_assets() {
        let image = asset(AssetKind::Image, ProjectId::new());
        let (service, _detector) = service(image.clone(), vec![(0.0, 1.0)]);
        assert!(matches!(
            service.shots(image.id).unwrap_err(),
            AppError::Domain(_)
        ));
        assert!(service.shots(AssetId::new()).is_err());
    }
}
