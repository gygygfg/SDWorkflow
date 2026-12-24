use rusqlite::params;

use sdw_app::ports::{AgentRepo, RepoResult};
use sdw_domain::agent::{AgentMessage, AgentRole, AgentSession, ToolCall};
use sdw_domain::ids::{AgentSessionId, ProjectId};

use crate::db::Db;
use crate::repo::{parse_enum, parse_id};

impl AgentRepo for Db {
    fn insert_session(&self, session: &AgentSession) -> RepoResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO agent_session \
                 (id, project_id, title, identity, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    session.id.to_string(),
                    session.project_id.map(|p| p.to_string()),
                    session.title,
                    session.identity,
                    session.created_at,
                    session.updated_at
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn update_session(&self, session: &AgentSession) -> RepoResult<()> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "UPDATE agent_session SET project_id = ?2, title = ?3, identity = ?4, \
                 updated_at = ?5 WHERE id = ?1",
                params![
                    session.id.to_string(),
                    session.project_id.map(|p| p.to_string()),
                    session.title,
                    session.identity,
                    session.updated_at
                ],
            )?;
            if changed == 0 {
                return Err(crate::db::StoreError::NotFound(session.id.to_string()));
            }
            Ok(())
        })
        .map_err(Into::into)
    }

    fn delete_session(&self, id: &AgentSessionId) -> RepoResult<bool> {
        self.with_conn(|conn| {
            let changed = conn.execute(
                "DELETE FROM agent_session WHERE id = ?1",
                params![id.to_string()],
            )?;
            Ok(changed > 0)
        })
        .map_err(Into::into)
    }

    fn get_session(&self, id: &AgentSessionId) -> RepoResult<Option<AgentSession>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, title, created_at, updated_at, identity \
                 FROM agent_session WHERE id = ?1",
            )?;
            let mut rows = stmt.query_map(params![id.to_string()], session_from_row)?;
            Ok(rows.next().transpose()?)
        })
        .map_err(Into::into)
    }

    fn list_sessions(
        &self,
        project_id: Option<&ProjectId>,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<AgentSession>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, title, created_at, updated_at, identity \
                 FROM agent_session \
                 WHERE (?1 IS NULL OR project_id = ?1) \
                   AND (?2 IS NULL OR id < ?2) \
                 ORDER BY id DESC LIMIT ?3",
            )?;
            let rows = stmt.query_map(
                params![
                    project_id.map(|p| p.to_string()),
                    after.map(str::to_string),
                    limit as i64
                ],
                session_from_row,
            )?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .map_err(Into::into)
    }

    fn list_visible_sessions(
        &self,
        project_id: Option<&ProjectId>,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<AgentSession>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, title, created_at, updated_at, identity \
                 FROM agent_session \
                 WHERE (?1 IS NULL OR project_id = ?1) \
                   AND (?2 IS NULL OR id < ?2) \
                   AND identity NOT IN (?3, ?4) \
                 ORDER BY id DESC LIMIT ?5",
            )?;
            let rows = stmt.query_map(
                params![
                    project_id.map(|p| p.to_string()),
                    after.map(str::to_string),
                    sdw_domain::agent::PROMPT_REFINER_IDENTITY,
                    sdw_domain::agent::REVIEW_CHECKER_IDENTITY,
                    limit as i64
                ],
                session_from_row,
            )?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
        .map_err(Into::into)
    }

    fn append_message(&self, message: &AgentMessage) -> RepoResult<()> {
        let tool_calls = serde_json::to_string(&message.tool_calls)
            .map_err(|e| sdw_app::ports::RepoError::Other(e.to_string()))?;
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO agent_message \
                 (id, session_id, role, content, tool_calls_json, tool_call_id, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    message.id.to_string(),
                    message.session_id.to_string(),
                    message.role.as_str(),
                    message.content,
                    tool_calls,
                    message.tool_call_id,
                    message.created_at
                ],
            )?;
            Ok(())
        })
        .map_err(Into::into)
    }

    fn messages(&self, session_id: &AgentSessionId, limit: usize) -> RepoResult<Vec<AgentMessage>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, session_id, role, content, tool_calls_json, tool_call_id, created_at \
                 FROM agent_message WHERE session_id = ?1 \
                 ORDER BY created_at DESC, id DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(
                params![session_id.to_string(), limit as i64],
                message_from_row,
            )?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            out.reverse();
            Ok(out)
        })
        .map_err(Into::into)
    }
}

fn session_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AgentSession> {
    let project_id = match row.get::<_, Option<String>>(1)? {
        Some(raw) => Some(parse_id::<ProjectId>(raw)?),
        None => None,
    };
    Ok(AgentSession {
        id: parse_id::<AgentSessionId>(row.get(0)?)?,
        project_id,
        title: row.get(2)?,
        identity: row.get(5)?,
        created_at: row.get(3)?,
        updated_at: row.get(4)?,
    })
}

fn message_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AgentMessage> {
    let raw_calls: String = row.get(4)?;
    let tool_calls: Vec<ToolCall> = serde_json::from_str(&raw_calls).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(AgentMessage {
        id: parse_id(row.get(0)?)?,
        session_id: parse_id(row.get(1)?)?,
        role: parse_enum(row.get(2)?, AgentRole::parse)?,
        content: row.get(3)?,
        tool_calls,
        tool_call_id: row.get(5)?,
        created_at: row.get(6)?,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::repo::make_project;

    fn session(project_id: Option<ProjectId>, title: &str) -> AgentSession {
        AgentSession::new(AgentSessionId::new(), project_id, Some(title)).unwrap()
    }

    #[test]
    fn session_and_message_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let session = session(None, "对话");
        AgentRepo::insert_session(&db, &session).unwrap();
        assert_eq!(
            AgentRepo::get_session(&db, &session.id)
                .unwrap()
                .unwrap()
                .title,
            "对话"
        );

        let user = AgentMessage::user(session.id, "hello").unwrap();
        AgentRepo::append_message(&db, &user).unwrap();
        let call = ToolCall::new("call-1", "project_list", json!({"limit": 5})).unwrap();
        let assistant = AgentMessage::assistant(session.id, "查一下", vec![call]).unwrap();
        AgentRepo::append_message(&db, &assistant).unwrap();
        let tool = AgentMessage::tool(session.id, "call-1", "{\"ok\":true}").unwrap();
        AgentRepo::append_message(&db, &tool).unwrap();

        let messages = AgentRepo::messages(&db, &session.id, 10).unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0].role, AgentRole::User);
        assert_eq!(messages[1].tool_calls[0].arguments["limit"], 5);
        assert_eq!(messages[2].tool_call_id.as_deref(), Some("call-1"));

        let limited = AgentRepo::messages(&db, &session.id, 2).unwrap();
        assert_eq!(limited.len(), 2);
        assert_eq!(limited[1].role, AgentRole::Tool);
    }

    #[test]
    fn update_session_changes_title_and_missing_is_not_found() {
        let db = Db::open_in_memory().unwrap();
        let mut stored = session(None, "旧标题");
        AgentRepo::insert_session(&db, &stored).unwrap();
        stored.rename("新标题").unwrap();
        AgentRepo::update_session(&db, &stored).unwrap();
        assert_eq!(
            AgentRepo::get_session(&db, &stored.id)
                .unwrap()
                .unwrap()
                .title,
            "新标题"
        );

        let mut missing = session(Some(ProjectId::new()), "x");
        missing.project_id = None;
        assert!(AgentRepo::update_session(&db, &missing).is_err());
    }

    #[test]
    fn sessions_filter_by_project_and_use_id_cursor() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let global = session(None, "global");
        let scoped = session(Some(p.id), "scoped");
        AgentRepo::insert_session(&db, &global).unwrap();
        AgentRepo::insert_session(&db, &scoped).unwrap();

        let all = AgentRepo::list_sessions(&db, None, 10, None).unwrap();
        assert_eq!(all.len(), 2);

        let only = AgentRepo::list_sessions(&db, Some(&p.id), 10, None).unwrap();
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].id, scoped.id);

        let first = AgentRepo::list_sessions(&db, None, 1, None).unwrap();
        assert_eq!(first.len(), 1);
        let second =
            AgentRepo::list_sessions(&db, None, 1, Some(&first[0].id.to_string())).unwrap();
        assert_eq!(second.len(), 1);
        assert_ne!(second[0].id, first[0].id);
    }

    #[test]
    fn deleting_project_or_session_cascades() {
        let db = Db::open_in_memory().unwrap();
        let p = make_project(&db, "p");
        let scoped = session(Some(p.id), "scoped");
        AgentRepo::insert_session(&db, &scoped).unwrap();
        let message = AgentMessage::user(scoped.id, "hi").unwrap();
        AgentRepo::append_message(&db, &message).unwrap();

        sdw_app::ports::ProjectRepo::delete(&db, &p.id).unwrap();
        assert!(AgentRepo::get_session(&db, &scoped.id).unwrap().is_none());
        assert!(AgentRepo::messages(&db, &scoped.id, 10).unwrap().is_empty());
    }
}
