//! ASR 结果回填时间轴：把转写分段写成文本轨道字幕。

use std::sync::Arc;

use sdw_domain::ids::JobId;
use sdw_domain::job::{JobKind, JobState};
use sdw_domain::timeline::{TimelineClip, TimelineDoc, TrackKind};

use crate::error::AppError;
use crate::ports::{JobRepo, TimelineRecord};
use crate::timeline::TimelineService;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsrApplyMode {
    Replace,
    Append,
}

impl AsrApplyMode {
    pub fn parse(value: &str) -> Result<Self, AppError> {
        match value {
            "replace" => Ok(Self::Replace),
            "append" => Ok(Self::Append),
            other => Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!("未知 ASR 回填模式: {other}"),
            ))),
        }
    }
}

pub struct AsrService {
    jobs: Arc<dyn JobRepo>,
    timelines: Arc<TimelineService>,
}

impl AsrService {
    pub fn new(jobs: Arc<dyn JobRepo>, timelines: Arc<TimelineService>) -> Self {
        Self { jobs, timelines }
    }

    /// 把已完成的 ASR 作业分段写成文本轨道。`expected_revision` 与普通时间轴保存一致。
    pub fn apply(
        &self,
        job_id: JobId,
        expected_revision: u64,
        mode: AsrApplyMode,
    ) -> Result<TimelineRecord, AppError> {
        let job = self
            .jobs
            .get(&job_id)?
            .ok_or_else(|| AppError::not_found(format!("作业 {job_id} 不存在")))?;
        if job.kind != JobKind::Asr {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "只有 asr 作业可以回填字幕",
            )));
        }
        if job.state != JobState::Succeeded {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "ASR 作业还没有成功完成",
            )));
        }
        let segments = job
            .output
            .as_ref()
            .and_then(|output| output.get("segments"))
            .and_then(serde_json::Value::as_array)
            .filter(|segments| !segments.is_empty())
            .ok_or_else(|| {
                AppError::Domain(sdw_domain::DomainError::validation(
                    "ASR 结果没有分段时间戳，不能回填时间轴",
                ))
            })?;

        let current = self.timelines.get(job.project_id)?;
        let mut doc = current.doc;
        let track_index = ensure_text_track(&mut doc);
        if mode == AsrApplyMode::Replace {
            doc.tracks[track_index].clips.clear();
        }
        let mut last_end = doc.tracks[track_index]
            .clips
            .iter()
            .map(TimelineClip::end_ms)
            .max()
            .unwrap_or(0);

        let mut inserted = 0usize;
        for segment in segments {
            let text = segment
                .get("text")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty());
            let Some(text) = text else { continue };
            let start = segment
                .get("start")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
                .max(0.0);
            let end = segment
                .get("end")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(start + 1.0)
                .max(start + 0.1);
            let start_ms = ((start * 1000.0).round() as u64).max(last_end);
            let end_ms = ((end * 1000.0).round() as u64).max(start_ms + 100);
            if start_ms >= sdw_domain::timeline::MAX_TIMELINE_MS {
                break;
            }
            let duration_ms =
                (end_ms - start_ms).min(sdw_domain::timeline::MAX_TIMELINE_MS - start_ms);
            doc.tracks[track_index].clips.push(TimelineClip {
                id: format!("asr_{}", uuid::Uuid::now_v7()),
                asset_id: None,
                start_ms,
                duration_ms,
                label: text.chars().take(40).collect(),
                transition: None,
                text: text.chars().take(2000).collect(),
                transform: None,
                effect: None,
                enabled: true,
                speed: 1.0,
                volume: 1.0,
                fade_in_ms: 0,
                fade_out_ms: 0,
                source_in_ms: 0,
            });
            last_end = start_ms + duration_ms;
            inserted += 1;
        }
        if inserted == 0 {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "ASR 分段没有可用文本",
            )));
        }
        self.timelines.save(job.project_id, doc, expected_revision)
    }
}

fn ensure_text_track(doc: &mut TimelineDoc) -> usize {
    if let Some(index) = doc
        .tracks
        .iter()
        .position(|track| track.kind == TrackKind::Text)
    {
        return index;
    }
    let mut suffix = 1;
    let id = loop {
        let candidate = format!("t{suffix}");
        if doc.tracks.iter().all(|track| track.id != candidate) {
            break candidate;
        }
        suffix += 1;
    };
    doc.tracks.push(sdw_domain::timeline::TimelineTrack {
        id,
        kind: TrackKind::Text,
        clips: Vec::new(),
        muted: false,
        locked: false,
        hidden: false,
    });
    doc.tracks.len() - 1
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use sdw_domain::branch::Branch;
    use sdw_domain::ids::{BranchId, ProjectId};
    use sdw_domain::job::Job;
    use sdw_domain::project::Project;
    use serde_json::json;

    use sdw_domain::events::EventTopic;

    use super::*;
    use crate::ports::{BranchRepo, EventSink, ProjectRepo, RepoResult, TimelineRepo};

    #[derive(Default)]
    struct Jobs {
        rows: Mutex<BTreeMap<String, Job>>,
    }

    impl JobRepo for Jobs {
        fn insert(&self, job: &Job) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(job.id.to_string(), job.clone());
            Ok(())
        }
        fn list(
            &self,
            _project_id: Option<&ProjectId>,
            _limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<Job>> {
            Ok(Vec::new())
        }
        fn get(&self, id: &JobId) -> RepoResult<Option<Job>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn update(&self, job: &Job) -> RepoResult<bool> {
            self.rows
                .lock()
                .unwrap()
                .insert(job.id.to_string(), job.clone());
            Ok(true)
        }
        fn claim_next(&self) -> RepoResult<Option<Job>> {
            Ok(None)
        }
    }

    #[derive(Default)]
    struct Projects {
        rows: Mutex<BTreeMap<String, Project>>,
    }

    impl crate::ports::ProjectRepo for Projects {
        fn insert(&self, project: &Project) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(project.id.to_string(), project.clone());
            Ok(())
        }
        fn list(&self, _limit: usize, _after: Option<&str>) -> RepoResult<Vec<Project>> {
            Ok(self.rows.lock().unwrap().values().cloned().collect())
        }
        fn get(&self, id: &ProjectId) -> RepoResult<Option<Project>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn update(&self, _project: &Project) -> RepoResult<()> {
            Ok(())
        }
        fn delete(&self, _id: &ProjectId) -> RepoResult<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct Timelines {
        rows: Mutex<BTreeMap<String, TimelineRecord>>,
    }

    fn timeline_key(project_id: &ProjectId, branch_id: &BranchId) -> String {
        format!("{project_id}/{branch_id}")
    }

    impl TimelineRepo for Timelines {
        fn get(
            &self,
            project_id: &ProjectId,
            branch_id: &BranchId,
        ) -> RepoResult<Option<TimelineRecord>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .get(&timeline_key(project_id, branch_id))
                .cloned())
        }
        fn upsert(&self, record: &TimelineRecord) -> RepoResult<()> {
            self.rows.lock().unwrap().insert(
                timeline_key(&record.project_id, &record.branch_id),
                record.clone(),
            );
            Ok(())
        }
    }

    #[derive(Default)]
    struct Branches {
        rows: Mutex<BTreeMap<String, Branch>>,
    }

    impl BranchRepo for Branches {
        fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<Branch>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|b| b.project_id == *project_id)
                .cloned()
                .collect())
        }
        fn get(&self, project_id: &ProjectId, id: &BranchId) -> RepoResult<Option<Branch>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .get(&id.to_string())
                .filter(|b| b.project_id == *project_id)
                .cloned())
        }
        fn current(&self, project_id: &ProjectId) -> RepoResult<Option<Branch>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .find(|b| b.project_id == *project_id && b.is_current)
                .cloned())
        }
        fn insert(&self, branch: &Branch) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(branch.id.to_string(), branch.clone());
            Ok(())
        }
        fn set_current(
            &self,
            project_id: &ProjectId,
            branch_id: &BranchId,
            updated_at: i64,
        ) -> RepoResult<()> {
            let mut rows = self.rows.lock().unwrap();
            for branch in rows.values_mut() {
                if branch.project_id == *project_id {
                    branch.is_current = branch.id == *branch_id;
                    if branch.is_current {
                        branch.updated_at = updated_at;
                    }
                }
            }
            Ok(())
        }
    }

    #[derive(Default)]
    struct Events;

    impl EventSink for Events {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {}
    }

    struct Fixture {
        service: AsrService,
        jobs: Arc<Jobs>,
        project: Project,
    }

    fn fixture() -> Fixture {
        let jobs = Arc::new(Jobs::default());
        let projects = Arc::new(Projects::default());
        let project = Project::new(ProjectId::new(), "p", "/tmp/p").unwrap();
        projects.insert(&project).unwrap();
        let timelines = Arc::new(TimelineService::new(
            Arc::new(Timelines::default()),
            projects,
            Arc::new(Branches::default()),
            Arc::new(Events),
        ));
        Fixture {
            service: AsrService::new(jobs.clone(), timelines),
            jobs,
            project,
        }
    }

    fn asr_job(f: &Fixture, segments: serde_json::Value) -> Job {
        let mut job = Job::new(
            JobId::new(),
            f.project.id,
            JobKind::Asr,
            json!({"asset_id": "x"}),
        )
        .unwrap();
        job.claim().unwrap();
        job.succeed(json!({"text": "全文本", "segments": segments}))
            .unwrap();
        f.jobs.insert(&job).unwrap();
        job
    }

    #[test]
    fn applies_segments_to_text_track_and_preserves_others() {
        let f = fixture();
        let job = asr_job(
            &f,
            json!([
                {"start": 0.0, "end": 1.5, "text": "第一句"},
                {"start": 1.5, "end": 2.8, "text": "第二句"}
            ]),
        );
        let record = f.service.apply(job.id, 0, AsrApplyMode::Replace).unwrap();
        assert_eq!(record.revision, 1);
        let text_track = record
            .doc
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Text)
            .unwrap();
        assert_eq!(text_track.clips.len(), 2);
        assert_eq!(text_track.clips[0].start_ms, 0);
        assert_eq!(text_track.clips[0].duration_ms, 1500);
        assert_eq!(text_track.clips[1].text, "第二句");
        assert_eq!(text_track.clips[1].start_ms, 1500);
    }

    #[test]
    fn append_and_replace_are_distinct() {
        let f = fixture();
        let first = asr_job(&f, json!([{"start": 0.0, "end": 1.0, "text": "A"}]));
        let first = f.service.apply(first.id, 0, AsrApplyMode::Replace).unwrap();

        let second = asr_job(&f, json!([{"start": 0.0, "end": 1.0, "text": "B"}]));
        let appended = f
            .service
            .apply(second.id, first.revision, AsrApplyMode::Append)
            .unwrap();
        let track = appended
            .doc
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Text)
            .unwrap();
        assert_eq!(track.clips.len(), 2);
        assert_eq!(track.clips[1].text, "B");
        assert_eq!(track.clips[1].start_ms, 1000);

        let third = asr_job(&f, json!([{"start": 0.0, "end": 1.0, "text": "C"}]));
        let replaced = f
            .service
            .apply(third.id, appended.revision, AsrApplyMode::Replace)
            .unwrap();
        let track = replaced
            .doc
            .tracks
            .iter()
            .find(|track| track.kind == TrackKind::Text)
            .unwrap();
        assert_eq!(track.clips.len(), 1);
        assert_eq!(track.clips[0].text, "C");
    }

    #[test]
    fn rejections_are_explicit() {
        let f = fixture();
        let job = asr_job(&f, json!([]));
        assert!(f.service.apply(job.id, 0, AsrApplyMode::Replace).is_err());
        assert!(f
            .service
            .apply(JobId::new(), 0, AsrApplyMode::Replace)
            .is_err());

        let mut not_done = Job::new(
            JobId::new(),
            f.project.id,
            JobKind::Asr,
            json!({"asset_id": "x"}),
        )
        .unwrap();
        f.jobs.insert(&not_done).unwrap();
        assert!(f
            .service
            .apply(not_done.id, 0, AsrApplyMode::Replace)
            .is_err());
        not_done.claim().unwrap();
        not_done
            .succeed(json!({"segments": [{"start": 0, "end": 1, "text": "x"}]}))
            .unwrap();
        f.jobs.insert(&not_done).unwrap();
        // 版本冲突也如实返回。
        assert!(f
            .service
            .apply(not_done.id, 99, AsrApplyMode::Replace)
            .is_err());
    }
}
