use serde::{Deserialize, Serialize};

use sdw_domain::episode::{Episode, EpisodeStatus};
use sdw_domain::ids::{EpisodeId, ProjectId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct CreateEpisodeRequest {
    #[serde(default)]
    pub number: Option<u32>,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub status: EpisodeStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct UpdateEpisodeRequest {
    #[serde(default)]
    pub number: Option<u32>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub status: Option<EpisodeStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct EpisodeResponse {
    pub id: EpisodeId,
    pub project_id: ProjectId,
    pub number: u32,
    pub title: String,
    pub summary: String,
    pub status: EpisodeStatus,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<Episode> for EpisodeResponse {
    fn from(episode: Episode) -> Self {
        Self {
            id: episode.id,
            project_id: episode.project_id,
            number: episode.number,
            title: episode.title,
            summary: episode.summary,
            status: episode.status,
            created_at: episode.created_at,
            updated_at: episode.updated_at,
        }
    }
}
