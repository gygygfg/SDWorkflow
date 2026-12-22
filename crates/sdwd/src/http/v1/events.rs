use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream::Stream;
use futures_util::StreamExt;
use serde::Deserialize;

use sdw_contract::events::EventEnvelope;

use crate::state::AppState;

/// 可选：断线重连从 `since`/`Last-Event-ID` 之后补事件；也可只看某个工程。
#[derive(Debug, Default, Deserialize)]
pub struct EventsQuery {
    #[serde(default)]
    pub since: Option<u64>,
    #[serde(default)]
    pub project_id: Option<String>,
}

pub async fn stream(
    State(state): State<Arc<AppState>>,
    Query(query): Query<EventsQuery>,
    headers: HeaderMap,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let epoch = state.events.epoch().to_string();
    let current = state.events.current_seq();
    let since = query
        .since
        .or_else(|| {
            headers
                .get("last-event-id")
                .and_then(|value| value.to_str().ok())
                .and_then(|raw| raw.trim().parse().ok())
        })
        .unwrap_or(0);
    let project = query.project_id.filter(|value| !value.trim().is_empty());
    let matches_project = {
        let project = project.clone();
        move |event_project: Option<&str>| match project.as_deref() {
            None => true,
            Some(expected) => event_project == Some(expected),
        }
    };

    // 先订阅再读历史，避免「读历史」和「开始收实时」之间丢事件。
    let rx = state.events.subscribe();

    let mut initial: Vec<Result<Event, Infallible>> = Vec::new();
    initial.push(Ok(sse_event(&EventEnvelope::hello(epoch.clone(), current))));

    let mut last = since;
    if since > 0 {
        match state.events.replay_since(since) {
            Some(events) => {
                for event in events {
                    if !matches_project(event.project_id.as_deref()) {
                        continue;
                    }
                    last = event.seq;
                    initial.push(Ok(sse_event(&EventEnvelope::invalidate_with_data(
                        epoch.clone(),
                        event.seq,
                        event.topic,
                        event.project_id,
                        event.data,
                    ))));
                }
            }
            None => initial.push(Ok(sse_event(&EventEnvelope::resync(
                epoch.clone(),
                current,
            )))),
        }
    }

    let rest = futures_util::stream::unfold(
        (rx, epoch, last, matches_project),
        |(mut rx, epoch, mut last, matches_project)| async move {
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        // 历史回放已经发过的事件不再重复。
                        if event.seq <= last {
                            continue;
                        }
                        last = event.seq;
                        if !matches_project(event.project_id.as_deref()) {
                            continue;
                        }
                        let env = EventEnvelope::invalidate_with_data(
                            epoch.clone(),
                            event.seq,
                            event.topic,
                            event.project_id,
                            event.data,
                        );
                        return Some((
                            Ok::<_, Infallible>(sse_event(&env)),
                            (rx, epoch, last, matches_project),
                        ));
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let env = EventEnvelope::resync(epoch.clone(), 0);
                        return Some((
                            Ok::<_, Infallible>(sse_event(&env)),
                            (rx, epoch, last, matches_project),
                        ));
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                }
            }
        },
    );

    Sse::new(futures_util::stream::iter(initial).chain(rest))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

fn sse_event(env: &EventEnvelope) -> Event {
    Event::default()
        .id(env.seq.to_string())
        .json_data(env)
        .unwrap_or_else(|_| Event::default().data("{}"))
}
