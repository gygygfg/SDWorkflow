//! 路由清单：契约层的手写单一事实源。
//!
//! `sdwd` 的 router 必须在测试里对账本清单，防止“加了接口没进契约”。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteInfo {
    pub method: &'static str,
    pub path: &'static str,
    pub feature: &'static str,
    pub auth: bool,
}

pub const ROUTES: &[RouteInfo] = &[
    RouteInfo {
        method: "GET",
        path: "/health",
        feature: "system",
        auth: false,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/health",
        feature: "system",
        auth: false,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/openapi.json",
        feature: "system",
        auth: false,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/models",
        feature: "models",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/models/install",
        feature: "models",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects",
        feature: "projects",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects",
        feature: "projects",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id",
        feature: "projects",
        auth: true,
    },
    RouteInfo {
        method: "PATCH",
        path: "/api/v1/projects/:id",
        feature: "projects",
        auth: true,
    },
    RouteInfo {
        method: "DELETE",
        path: "/api/v1/projects/:id",
        feature: "projects",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/branch-assets",
        feature: "branches",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/branches",
        feature: "branches",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/branches",
        feature: "branches",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/current-branch",
        feature: "branches",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/assets",
        feature: "assets",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/assets",
        feature: "assets",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/assets/:id",
        feature: "assets",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/assets/:id/versions",
        feature: "assets",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/assets/:id/file",
        feature: "assets",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/assets/:id/thumb",
        feature: "assets",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/assets/:id/shots",
        feature: "assets",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/assets/:id/labels",
        feature: "assets",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/assets/:id/review",
        feature: "review",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/assets/:id/reviews",
        feature: "review",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/adobe/open",
        feature: "adobe",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/adobe/psd",
        feature: "adobe",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/adobe/fla",
        feature: "adobe",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/adobe/premiere",
        feature: "adobe",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/adobe/assets/:id/document",
        feature: "adobe",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/adobe/assets/:id/psd/layer",
        feature: "adobe",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/adobe/assets/:id/psd/preview",
        feature: "adobe",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/adobe/assets/:id/import",
        feature: "adobe",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/adobe/assets/:id/download",
        feature: "adobe",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/jobs",
        feature: "jobs",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/jobs",
        feature: "jobs",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/jobs/:id",
        feature: "jobs",
        auth: true,
    },
    RouteInfo {
        method: "DELETE",
        path: "/api/v1/jobs/:id",
        feature: "jobs",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/jobs/:id/claim",
        feature: "jobs",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/jobs/:id/complete",
        feature: "jobs",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/jobs/:id/fail",
        feature: "jobs",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/jobs/:id/retry",
        feature: "jobs",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/jobs/:id/cancel",
        feature: "jobs",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/jobs/:id/asr/apply",
        feature: "jobs",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/timeline",
        feature: "timeline",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/packs",
        feature: "packs",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/packs",
        feature: "packs",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/packs/:id",
        feature: "packs",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/packs/:id/file",
        feature: "packs",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/packs/:id/verify",
        feature: "packs",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/packs/import",
        feature: "packs",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/exports",
        feature: "exports",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/exports/jianying",
        feature: "exports",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/exports",
        feature: "exports",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/exports/:id",
        feature: "exports",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/exports/:id/file",
        feature: "exports",
        auth: true,
    },
    RouteInfo {
        method: "PUT",
        path: "/api/v1/projects/:id/timeline",
        feature: "timeline",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/prompts/compile",
        feature: "prompts",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/prompts/refine",
        feature: "prompts",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/providers/status",
        feature: "providers",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/providers/catalog",
        feature: "providers",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/providers/discover",
        feature: "providers",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/sync/snapshot",
        feature: "sync",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/events",
        feature: "system",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/config/:kind",
        feature: "config",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/config/:kind/:name",
        feature: "config",
        auth: true,
    },
    RouteInfo {
        method: "PUT",
        path: "/api/v1/config/:kind/:name",
        feature: "config",
        auth: true,
    },
    RouteInfo {
        method: "DELETE",
        path: "/api/v1/config/:kind/:name",
        feature: "config",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/config/:kind/:name/versions",
        feature: "config",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/config/:kind/:name/resolve",
        feature: "config",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/agent/sessions",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/agent/sessions",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/agent/sessions/:id",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "PATCH",
        path: "/api/v1/agent/sessions/:id",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "DELETE",
        path: "/api/v1/agent/sessions/:id",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/agent/sessions/:id/messages",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/agent/sessions/:id/messages",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/agent/sessions/:id/execute",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/agent/sessions/:id/cancel",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/agent/tools",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/agent/tool-approvals/pending",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/agent/tool-approvals/:id/decision",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/agent/user-asks/pending",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/agent/user-asks/:id/answer",
        feature: "agent",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/cost/pending",
        feature: "cost",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/cost/budget",
        feature: "cost",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/cost/usage",
        feature: "cost",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/cost/bills",
        feature: "cost",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/cost/bills",
        feature: "cost",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/cost/bills/reconcile",
        feature: "cost",
        auth: true,
    },
    RouteInfo {
        method: "DELETE",
        path: "/api/v1/cost/bills/:id",
        feature: "cost",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/workflows",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/workflows",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/workflows",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/workflows",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/workflows/:id/copy",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/workflows/:id",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "PUT",
        path: "/api/v1/workflows/:id",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "DELETE",
        path: "/api/v1/workflows/:id",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/workflows/:id/runs",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/workflows/:id/runs",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/workflows/import",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/comfy/workflows",
        feature: "comfyui",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/comfy/workflows/:id",
        feature: "comfyui",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/workflows/:id/export",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/workflow-runs/:id",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/workflow-runs/:id/cancel",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/workflow-runs/:id/retry",
        feature: "workflows",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/diagnostics",
        feature: "system",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/diagnostics/logs",
        feature: "system",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/diagnostics/log-upload",
        feature: "system",
        auth: true,
    },
    RouteInfo {
        method: "PUT",
        path: "/api/v1/diagnostics/log-upload",
        feature: "system",
        auth: true,
    },
    RouteInfo {
        method: "DELETE",
        path: "/api/v1/diagnostics/log-upload",
        feature: "system",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/update/status",
        feature: "system",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/update/check",
        feature: "system",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/update/apply",
        feature: "system",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/update/mobile.apk",
        feature: "system",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/logs/upload",
        feature: "system",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/cost/:id/decision",
        feature: "cost",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/sources",
        feature: "sources",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/sources/:id",
        feature: "sources",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/sources/search",
        feature: "sources",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/sources/import",
        feature: "sources",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/blockout",
        feature: "blockout",
        auth: true,
    },
    RouteInfo {
        method: "PUT",
        path: "/api/v1/projects/:id/blockout",
        feature: "blockout",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/blockout/frames",
        feature: "blockout",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/blockout/video",
        feature: "blockout",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/export-check",
        feature: "exports",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/exports/batch",
        feature: "exports",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/episodes",
        feature: "projects",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/episodes",
        feature: "projects",
        auth: true,
    },
    RouteInfo {
        method: "PATCH",
        path: "/api/v1/episodes/:id",
        feature: "projects",
        auth: true,
    },
    RouteInfo {
        method: "DELETE",
        path: "/api/v1/episodes/:id",
        feature: "projects",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/characters",
        feature: "characters",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/projects/:id/characters",
        feature: "characters",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/characters",
        feature: "characters",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/characters",
        feature: "characters",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/characters/:id/copy",
        feature: "characters",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/characters/:id/thumbnail",
        feature: "characters",
        auth: true,
    },
    RouteInfo {
        method: "PUT",
        path: "/api/v1/characters/:id",
        feature: "characters",
        auth: true,
    },
    RouteInfo {
        method: "DELETE",
        path: "/api/v1/characters/:id",
        feature: "characters",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/jobs/batch/cancel",
        feature: "jobs",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/assets/:id/trash",
        feature: "assets",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/assets/:id/restore",
        feature: "assets",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/assets/:id/purge",
        feature: "assets",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/assets/search",
        feature: "assets",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/assets/review",
        feature: "review",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/projects/:id/review-summary",
        feature: "review",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/styles",
        feature: "styles",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/styles",
        feature: "styles",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/style-assets",
        feature: "styles",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/style-assets/:id/install",
        feature: "styles",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/styles/:id/frame",
        feature: "styles",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/styles/:id",
        feature: "styles",
        auth: true,
    },
    RouteInfo {
        method: "PUT",
        path: "/api/v1/styles/:id",
        feature: "styles",
        auth: true,
    },
    RouteInfo {
        method: "DELETE",
        path: "/api/v1/styles/:id",
        feature: "styles",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/styles/:id/copy",
        feature: "styles",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/effects",
        feature: "effects",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/effects",
        feature: "effects",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/effects/:id",
        feature: "effects",
        auth: true,
    },
    RouteInfo {
        method: "PUT",
        path: "/api/v1/effects/:id",
        feature: "effects",
        auth: true,
    },
    RouteInfo {
        method: "DELETE",
        path: "/api/v1/effects/:id",
        feature: "effects",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/effects/:id/copy",
        feature: "effects",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/devices/pairing-codes",
        feature: "devices",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/devices/pair",
        feature: "devices",
        auth: false,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/devices",
        feature: "devices",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/devices/:id/revoke",
        feature: "devices",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/p2p/status",
        feature: "p2p",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/p2p/info",
        feature: "p2p",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/relay/status",
        feature: "relay",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/relay/echo",
        feature: "relay",
        auth: false,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/lan/info",
        feature: "lan",
        auth: false,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/lan/ca.pem",
        feature: "lan",
        auth: false,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/platforms",
        feature: "platforms",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/platforms/:id",
        feature: "platforms",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/platforms/:id/login",
        feature: "platforms",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/platforms/:id/login/:session_id",
        feature: "platforms",
        auth: true,
    },
    RouteInfo {
        method: "DELETE",
        path: "/api/v1/platforms/:id/session",
        feature: "platforms",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/platforms/:id/publish",
        feature: "platforms",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/platforms/:id/publishes",
        feature: "platforms",
        auth: true,
    },
    RouteInfo {
        method: "POST",
        path: "/api/v1/platforms/:id/sync",
        feature: "platforms",
        auth: true,
    },
    RouteInfo {
        method: "GET",
        path: "/api/v1/platforms/:id/works",
        feature: "platforms",
        auth: true,
    },
];

pub fn inventory() -> &'static [RouteInfo] {
    ROUTES
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn routes_are_unique_and_absolute() {
        let mut seen = HashSet::new();
        for route in ROUTES {
            assert!(route.path.starts_with('/'), "{} 不是绝对路径", route.path);
            assert!(
                seen.insert((route.method, route.path)),
                "重复路由: {} {}",
                route.method,
                route.path
            );
        }
    }

    #[test]
    fn only_probes_are_public() {
        for route in ROUTES {
            if !route.auth {
                assert!(
                    matches!(
                        route.path,
                        "/health"
                            | "/api/v1/health"
                            | "/api/v1/openapi.json"
                            // 手机拿 CA/指纹与兑换配对码发生在持有 token 之前。
                            | "/api/v1/lan/info"
                            | "/api/v1/lan/ca.pem"
                            | "/api/v1/devices/pair"
                            // 公网自检：只回本机密钥签的 proof，不含本机信息。
                            | "/api/v1/relay/echo"
                    ),
                    "只有探活/证书/配对兑换接口可以免鉴权: {}",
                    route.path
                );
            }
        }
    }

    #[test]
    fn all_business_routes_are_under_v1() {
        for route in ROUTES {
            assert!(
                route.path == "/health" || route.path.starts_with("/api/v1/"),
                "业务路由必须在 /api/v1 下: {}",
                route.path
            );
        }
    }
}
