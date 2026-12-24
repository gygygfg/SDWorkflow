//! `/api/v1` 路由。每个域一个文件，handler 只做协议适配。

pub mod adobe;
pub mod agent;
pub mod assets;
pub mod blockout;
pub mod branches;
pub mod card_redraw;
pub mod characters;
pub mod comfy;
pub mod config;
pub mod cost;
pub mod devices;
pub mod effects;
pub mod episodes;
pub mod events;
pub mod exports;
pub mod jobs;
pub mod models;
pub mod p2p;
pub mod packs;
pub mod platforms;
pub mod projects;
pub mod prompts;
pub mod providers;
pub mod relay;
pub mod review;
pub mod sources;
pub mod styles;
pub mod system;
pub mod timeline;
pub mod update;
pub mod workflows;

use std::sync::Arc;

use axum::routing::{get, post, put};
use axum::Router;

use crate::state::AppState;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/health", get(system::health))
        .route("/diagnostics", get(system::diagnostics))
        .route("/diagnostics/logs", get(system::diagnostics_logs))
        .route(
            "/diagnostics/log-upload",
            get(system::get_log_upload_settings)
                .put(system::put_log_upload_settings)
                .delete(system::delete_log_upload_settings),
        )
        .route("/logs/upload", post(system::upload_logs))
        .route("/update/status", get(update::status))
        .route("/update/check", post(update::check))
        .route("/update/apply", post(update::apply))
        .route("/update/mobile.apk", get(update::mobile_apk))
        .route("/openapi.json", get(system::openapi))
        .route("/projects", get(projects::list).post(projects::create))
        .route(
            "/projects/:id",
            get(projects::get_project)
                .patch(projects::update)
                .delete(projects::delete),
        )
        .route(
            "/projects/:id/timeline",
            get(timeline::get).put(timeline::save),
        )
        .route("/projects/:id/branch-assets", get(branches::assets))
        .route(
            "/projects/:id/branches",
            get(branches::list).post(branches::create),
        )
        .route("/projects/:id/current-branch", post(branches::set_current))
        .route(
            "/projects/:id/workflows",
            get(workflows::list).post(workflows::create),
        )
        .route(
            "/workflows",
            get(workflows::list_library).post(workflows::create_library),
        )
        .route("/projects/:id/workflows/import", post(workflows::import))
        .route("/workflows/:id/export", get(workflows::export))
        .route("/workflows/:id/copy", post(workflows::copy))
        .route(
            "/workflows/:id",
            get(workflows::get)
                .put(workflows::update)
                .delete(workflows::delete),
        )
        .route(
            "/workflows/:id/runs",
            get(workflows::list_runs).post(workflows::start_run),
        )
        .route("/workflow-runs/:id", get(workflows::get_run))
        .route("/workflow-runs/:id/cancel", post(workflows::cancel_run))
        .route("/workflow-runs/:id/retry", post(workflows::retry_run))
        .route(
            "/projects/:id/blockout",
            get(blockout::get).put(blockout::save),
        )
        .route(
            "/projects/:id/blockout/frames",
            post(blockout::upload_frame),
        )
        .route(
            "/projects/:id/blockout/video",
            post(blockout::compose_video),
        )
        .route("/projects/:id/packs", get(packs::list).post(packs::create))
        .route("/packs/import", post(packs::import))
        .route("/packs/:id", get(packs::get))
        .route("/packs/:id/file", get(packs::file))
        .route("/packs/:id/verify", get(packs::verify))
        .route(
            "/projects/:id/exports",
            get(exports::list).post(exports::create),
        )
        .route(
            "/projects/:id/exports/jianying",
            post(exports::create_jianying),
        )
        .route("/projects/:id/export-check", get(exports::check))
        .route(
            "/projects/:id/characters",
            get(characters::list).post(characters::create),
        )
        .route(
            "/projects/:id/episodes",
            get(episodes::list).post(episodes::create),
        )
        .route(
            "/episodes/:id",
            axum::routing::patch(episodes::update).delete(episodes::delete),
        )
        .route(
            "/characters",
            get(characters::list_library).post(characters::create_library),
        )
        .route("/characters/:id/copy", post(characters::copy))
        .route("/characters/:id/thumbnail", get(characters::thumbnail))
        .route(
            "/characters/:id",
            put(characters::update).delete(characters::delete),
        )
        .route("/styles", get(styles::list).post(styles::create))
        .route("/style-assets", get(styles::assets))
        .route("/style-assets/:id/install", post(styles::install_asset))
        .route("/styles/:id/frame", get(styles::frame))
        .route("/styles/:id/copy", post(styles::copy))
        .route(
            "/styles/:id",
            get(styles::get).put(styles::update).delete(styles::delete),
        )
        .route("/effects", get(effects::list).post(effects::create))
        .route("/effects/:id/copy", post(effects::copy))
        .route(
            "/effects/:id",
            get(effects::get)
                .put(effects::update)
                .delete(effects::delete),
        )
        .route("/exports/batch", post(exports::batch))
        .route("/exports/:id", get(exports::get))
        .route("/exports/:id/file", get(exports::file))
        .route(
            "/projects/:id/assets",
            get(assets::list_for_project).post(assets::upload),
        )
        .route("/projects/:id/assets/search", get(assets::search))
        .route("/assets/:id", get(assets::get_asset))
        .route("/assets/:id/versions", get(assets::versions))
        .route("/assets/:id/trash", post(assets::trash))
        .route("/assets/:id/restore", post(assets::restore))
        .route("/assets/:id/purge", post(assets::purge))
        .route("/assets/:id/file", get(assets::file))
        .route("/projects/:id/adobe/open", post(adobe::open))
        .route("/projects/:id/adobe/psd", post(adobe::save_psd))
        .route("/projects/:id/adobe/fla", post(adobe::export_fla))
        .route("/projects/:id/adobe/premiere", post(adobe::export_premiere))
        .route("/adobe/assets/:id/document", get(adobe::document))
        .route("/adobe/assets/:id/psd/layer", get(adobe::psd_layer))
        .route("/adobe/assets/:id/psd/preview", get(adobe::psd_preview))
        .route("/adobe/assets/:id/import", post(adobe::import_timeline))
        .route("/adobe/assets/:id/download", get(adobe::download))
        .route("/assets/:id/thumb", get(assets::thumb))
        .route("/assets/:id/shots", post(assets::shots))
        .route("/assets/:id/labels", get(assets::labels))
        .route("/assets/review", post(review::batch))
        .route("/assets/:id/review", post(review::review))
        .route("/projects/:id/review-summary", get(review::summary))
        .route("/assets/:id/reviews", get(review::notes))
        .route("/config/:kind", get(config::list))
        .route(
            "/config/:kind/:name",
            get(config::get).put(config::set).delete(config::delete),
        )
        .route("/config/:kind/:name/versions", get(config::versions))
        .route("/config/:kind/:name/resolve", get(config::resolve))
        .route("/prompts/compile", post(prompts::compile))
        .route("/prompts/refine", post(prompts::refine))
        .route("/jobs", get(jobs::list).post(jobs::create))
        .route("/jobs/:id", get(jobs::get_job).delete(jobs::delete))
        .route("/jobs/:id/claim", post(jobs::claim))
        .route("/jobs/:id/complete", post(jobs::complete))
        .route("/jobs/:id/fail", post(jobs::fail))
        .route("/jobs/:id/retry", post(jobs::retry))
        .route("/jobs/batch/cancel", post(jobs::batch_cancel))
        .route("/jobs/:id/cancel", post(jobs::cancel))
        .route("/jobs/:id/asr/apply", post(jobs::apply_asr))
        .route("/comfy/workflows", get(comfy::list))
        .route("/comfy/workflows/:id", get(comfy::get))
        .route("/sync/snapshot", get(system::sync_snapshot))
        .route("/providers/status", get(providers::status))
        .route("/providers/catalog", get(providers::catalog))
        .route("/providers/discover", post(providers::discover))
        .route("/models", get(models::list))
        .route("/models/install", post(models::install))
        .route("/events", get(events::stream))
        .route(
            "/agent/sessions",
            get(agent::list_sessions).post(agent::create_session),
        )
        .route(
            "/agent/sessions/:id",
            get(agent::get_session)
                .patch(agent::update_session)
                .delete(agent::delete_session),
        )
        .route(
            "/agent/sessions/:id/messages",
            get(agent::messages).post(agent::chat),
        )
        .route(
            "/agent/sessions/:id/execute",
            post(agent::execute_code_block),
        )
        .route("/agent/sessions/:id/cancel", post(agent::cancel_chat))
        .route("/agent/tools", get(agent::tools))
        .route(
            "/agent/tool-approvals/pending",
            get(agent::tool_approvals_pending),
        )
        .route(
            "/agent/tool-approvals/:id/decision",
            post(agent::decide_tool_approval),
        )
        .route("/agent/user-asks/pending", get(agent::user_asks_pending))
        .route("/agent/user-asks/:id/answer", post(agent::answer_user_ask))
        .route("/cost/pending", get(cost::pending))
        .route("/cost/budget", get(cost::budget))
        .route("/cost/usage", get(cost::usage))
        .route("/cost/bills", get(cost::list_bills).post(cost::create_bill))
        .route("/cost/bills/reconcile", get(cost::reconcile_bills))
        .route("/cost/bills/:id", axum::routing::delete(cost::delete_bill))
        .route("/cost/:id/decision", post(cost::decide))
        .route("/platforms", get(platforms::list))
        .route("/platforms/:id", get(platforms::get))
        .route("/platforms/:id/login", post(platforms::login))
        .route(
            "/platforms/:id/login/:session_id",
            get(platforms::login_status),
        )
        .route(
            "/platforms/:id/session",
            axum::routing::delete(platforms::logout),
        )
        .route("/platforms/:id/publish", post(platforms::publish))
        .route("/platforms/:id/publishes", get(platforms::publishes))
        .route("/platforms/:id/sync", post(platforms::sync))
        .route("/platforms/:id/works", get(platforms::works))
        .route("/sources", get(sources::list))
        .route("/sources/search", post(sources::search))
        .route("/sources/import", post(sources::import))
        .route("/sources/:id", get(sources::get))
        // 设备配对：证书信息/兑换码公开，其余需要鉴权。
        .route("/lan/info", get(crate::http::lan::info))
        .route("/lan/ca.pem", get(crate::http::lan::ca_pem))
        .route("/devices/pairing-codes", post(devices::create_pairing_code))
        .route("/devices/pair", post(devices::pair))
        .route("/devices", get(devices::list))
        .route("/devices/:id/revoke", post(devices::revoke))
        .route("/p2p/status", get(p2p::status))
        .route("/p2p/info", get(p2p::info))
        .route("/relay/status", get(relay::status))
        .route("/relay/echo", get(relay::echo))
}
