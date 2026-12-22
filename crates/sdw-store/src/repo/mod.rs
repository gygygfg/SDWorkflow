//! 仓储 trait 的 SQLite 实现。

pub mod agent;
pub mod assets;
pub mod bills;
pub mod blockout;
pub mod branch;
pub mod characters;
pub mod config;
pub mod cost;
pub mod device;
pub mod episodes;
pub mod export;
pub mod jobs;
pub mod pack;
pub mod platform;
pub mod projects;
pub mod resource_cards;
pub mod review;
pub mod timeline;
pub mod workflows;

use std::str::FromStr;

use rusqlite::types::Type;
use sdw_app::ports::RepoError;

#[cfg(test)]
use crate::db::Db;
use crate::db::StoreError;

impl From<StoreError> for RepoError {
    fn from(value: StoreError) -> Self {
        match value {
            StoreError::NotFound(message) => RepoError::NotFound(message),
            StoreError::Conflict(message) => RepoError::Conflict(message),
            StoreError::Sqlite(rusqlite::Error::SqliteFailure(err, message))
                if err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                RepoError::Conflict(
                    message
                        .map(|m| m.to_string())
                        .unwrap_or_else(|| "数据库约束冲突".into()),
                )
            }
            other => RepoError::Other(other.to_string()),
        }
    }
}

pub(crate) fn parse_id<T>(raw: String) -> rusqlite::Result<T>
where
    T: FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    raw.parse::<T>()
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(e)))
}

pub(crate) fn parse_json<T>(raw: String) -> rusqlite::Result<T>
where
    T: serde::de::DeserializeOwned,
{
    serde_json::from_str(&raw)
        .map_err(|error| rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(error)))
}

pub(crate) fn parse_enum<T>(
    raw: String,
    parse: impl Fn(&str) -> Result<T, sdw_domain::DomainError>,
) -> rusqlite::Result<T>
where
    T: 'static,
{
    parse(&raw).map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(e)))
}

#[cfg(test)]
pub(crate) fn make_project(db: &Db, name: &str) -> sdw_domain::project::Project {
    use sdw_app::ports::ProjectRepo;
    let project = sdw_domain::project::Project::new(
        sdw_domain::ids::ProjectId::new(),
        name,
        format!("/tmp/{name}"),
    )
    .unwrap();
    ProjectRepo::insert(db, &project).unwrap();
    project
}
