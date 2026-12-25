//! 模型调用调度：远程路由直接执行，loopback 本地模型全局串行。
//!
//! 作业拆成单次调用后，远程调用可以立即并发；本机模型、ComfyUI 等 loopback
//! 运行时共用一把单槽信号量，避免多个 worker / 批量调用同时压到本机。

use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use sdw_app::model_executor::is_loopback_url;
use sdw_app::ports::{
    AgentModel, AgentReply, GatewayError, GeneratedMedia, ImageEditRequest, MediaRequest,
    ModelGateway, ModelRoute, Transcription, TranscriptionRequest, UsageStats, VisionRequest,
    VisionResult,
};
use sdw_domain::agent::{AgentMessage, ToolSpec};

use crate::model_availability::ModelAvailabilityStore;

pub struct ScheduledModelGateway<G> {
    inner: Arc<G>,
    local: Arc<Semaphore>,
    availability: Option<ModelAvailabilityStore>,
}

impl<G> ScheduledModelGateway<G> {
    pub fn new(inner: Arc<G>) -> Self {
        Self {
            inner,
            local: Arc::new(Semaphore::new(1)),
            availability: None,
        }
    }

    pub fn with_availability(mut self, availability: ModelAvailabilityStore) -> Self {
        self.availability = Some(availability);
        self
    }

    fn observe<T>(&self, route: &ModelRoute, result: &Result<T, GatewayError>) {
        let Some(availability) = &self.availability else {
            return;
        };
        match result {
            Ok(_) => {
                availability.record_success(&route.provider, Some(&route.base_url), &route.model)
            }
            Err(GatewayError::Unavailable(message) | GatewayError::Failed(message)) => {
                availability.record_failure(
                    &route.provider,
                    Some(&route.base_url),
                    &route.model,
                    message,
                );
            }
        }
    }

    async fn local_permit(&self, route: &ModelRoute) -> Option<OwnedSemaphorePermit> {
        if !is_loopback_url(&route.base_url) {
            return None;
        }
        Some(
            self.local
                .clone()
                .acquire_owned()
                .await
                .expect("本地模型串行锁不会关闭"),
        )
    }
}

#[async_trait]
impl<G: ModelGateway> ModelGateway for ScheduledModelGateway<G> {
    async fn chat(
        &self,
        route: &ModelRoute,
        prompt: &str,
        max_tokens: u64,
    ) -> Result<String, GatewayError> {
        let _permit = self.local_permit(route).await;
        let result = self.inner.chat(route, prompt, max_tokens).await;
        self.observe(route, &result);
        result
    }

    async fn chat_with_usage(
        &self,
        route: &ModelRoute,
        prompt: &str,
        max_tokens: u64,
    ) -> Result<(String, UsageStats), GatewayError> {
        let _permit = self.local_permit(route).await;
        let result = self.inner.chat_with_usage(route, prompt, max_tokens).await;
        self.observe(route, &result);
        result
    }

    async fn vision(
        &self,
        route: &ModelRoute,
        request: &VisionRequest,
    ) -> Result<VisionResult, GatewayError> {
        let _permit = self.local_permit(route).await;
        let result = self.inner.vision(route, request).await;
        self.observe(route, &result);
        result
    }

    async fn transcribe(
        &self,
        route: &ModelRoute,
        request: &TranscriptionRequest,
    ) -> Result<Transcription, GatewayError> {
        let _permit = self.local_permit(route).await;
        let result = self.inner.transcribe(route, request).await;
        self.observe(route, &result);
        result
    }

    async fn media(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        let _permit = self.local_permit(route).await;
        let result = self.inner.media(route, request).await;
        self.observe(route, &result);
        result
    }

    async fn edit_image(
        &self,
        route: &ModelRoute,
        request: &ImageEditRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        let _permit = self.local_permit(route).await;
        let result = self.inner.edit_image(route, request).await;
        self.observe(route, &result);
        result
    }
}

#[async_trait]
impl<G: AgentModel> AgentModel for ScheduledModelGateway<G> {
    async fn chat(
        &self,
        route: &ModelRoute,
        messages: &[AgentMessage],
        tools: &[ToolSpec],
        max_output_tokens: u64,
    ) -> Result<AgentReply, GatewayError> {
        let _permit = self.local_permit(route).await;
        let result = self
            .inner
            .chat(route, messages, tools, max_output_tokens)
            .await;
        self.observe(route, &result);
        result
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::model_availability::ModelAvailabilityStore;

    #[derive(Default)]
    struct ProbeGateway {
        active: AtomicUsize,
        max_active: AtomicUsize,
        calls: AtomicUsize,
    }

    impl ProbeGateway {
        async fn probe<T>(&self, value: T) -> T {
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active.fetch_max(active, Ordering::SeqCst);
            self.calls.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(25)).await;
            self.active.fetch_sub(1, Ordering::SeqCst);
            value
        }
    }

    #[async_trait]
    impl ModelGateway for ProbeGateway {
        async fn chat(
            &self,
            _route: &ModelRoute,
            prompt: &str,
            _max_tokens: u64,
        ) -> Result<String, GatewayError> {
            Ok(self.probe(format!("chat:{prompt}")).await)
        }

        async fn chat_with_usage(
            &self,
            route: &ModelRoute,
            prompt: &str,
            max_tokens: u64,
        ) -> Result<(String, UsageStats), GatewayError> {
            Ok((
                ModelGateway::chat(self, route, prompt, max_tokens).await?,
                UsageStats::default(),
            ))
        }

        async fn vision(
            &self,
            _route: &ModelRoute,
            request: &VisionRequest,
        ) -> Result<VisionResult, GatewayError> {
            Ok(self
                .probe(VisionResult {
                    text: request.prompt.clone(),
                    usage: UsageStats::default(),
                })
                .await)
        }

        async fn transcribe(
            &self,
            _route: &ModelRoute,
            request: &TranscriptionRequest,
        ) -> Result<Transcription, GatewayError> {
            Ok(self
                .probe(Transcription {
                    text: request.filename.clone(),
                    seconds: 0.0,
                    segments: Vec::new(),
                })
                .await)
        }

        async fn media(
            &self,
            _route: &ModelRoute,
            request: &MediaRequest,
        ) -> Result<GeneratedMedia, GatewayError> {
            Ok(self
                .probe(GeneratedMedia {
                    bytes: request.prompt.as_bytes().to_vec(),
                    mime: "image/png".into(),
                    usage: UsageStats::default(),
                })
                .await)
        }

        async fn edit_image(
            &self,
            _route: &ModelRoute,
            request: &ImageEditRequest,
        ) -> Result<GeneratedMedia, GatewayError> {
            Ok(self
                .probe(GeneratedMedia {
                    bytes: request.prompt.as_bytes().to_vec(),
                    mime: request.mime.clone(),
                    usage: UsageStats::default(),
                })
                .await)
        }
    }

    #[async_trait]
    impl AgentModel for ProbeGateway {
        async fn chat(
            &self,
            _route: &ModelRoute,
            _messages: &[AgentMessage],
            _tools: &[ToolSpec],
            _max_output_tokens: u64,
        ) -> Result<AgentReply, GatewayError> {
            Ok(self.probe(AgentReply::default()).await)
        }
    }

    fn route(base_url: &str) -> ModelRoute {
        ModelRoute {
            provider: "openai_compatible".into(),
            base_url: base_url.into(),
            model: "m".into(),
            api_key_env: None,
            timeout_secs: 30,
            options: json!({}),
        }
    }

    fn media_request() -> MediaRequest {
        MediaRequest {
            kind: sdw_domain::job::JobKind::Image,
            prompt: "cat".into(),
            count: 1,
            width: 1024,
            height: 1024,
            fps: 24,
            duration_s: 0.0,
            options: json!({}),
        }
    }

    #[tokio::test]
    async fn local_calls_share_one_serial_slot_across_gateway_traits() {
        let inner = Arc::new(ProbeGateway::default());
        let scheduler = Arc::new(ScheduledModelGateway::new(inner.clone()));
        let route = route("http://127.0.0.1:8188");
        let mut tasks = Vec::new();
        for index in 0..4 {
            let scheduler = scheduler.clone();
            let route = route.clone();
            tasks.push(tokio::spawn(async move {
                if index % 2 == 0 {
                    ModelGateway::media(scheduler.as_ref(), &route, &media_request())
                        .await
                        .unwrap();
                } else {
                    AgentModel::chat(scheduler.as_ref(), &route, &[], &[], 16)
                        .await
                        .unwrap();
                }
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(inner.calls.load(Ordering::SeqCst), 4);
        assert_eq!(inner.max_active.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn remote_calls_do_not_wait_for_local_slot() {
        let inner = Arc::new(ProbeGateway::default());
        let scheduler = Arc::new(ScheduledModelGateway::new(inner.clone()));
        let local_route = route("http://127.0.0.1:8188");
        let remote_route = route("https://api.example.com/v1");
        let mut tasks = Vec::new();
        let local_scheduler = scheduler.clone();
        let local_request = media_request();
        tasks.push(tokio::spawn(async move {
            ModelGateway::media(local_scheduler.as_ref(), &local_route, &local_request)
                .await
                .unwrap();
        }));
        tokio::task::yield_now().await;
        for _ in 0..4 {
            let scheduler = scheduler.clone();
            let route = remote_route.clone();
            tasks.push(tokio::spawn(async move {
                ModelGateway::media(scheduler.as_ref(), &route, &media_request())
                    .await
                    .unwrap();
            }));
        }
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(inner.calls.load(Ordering::SeqCst), 5);
        assert!(inner.max_active.load(Ordering::SeqCst) >= 2);
    }

    #[test]
    fn availability_store_observes_real_routes_without_rewriting_errors() {
        let dir = std::env::temp_dir().join(format!(
            "sdw-scheduler-availability-{}",
            uuid::Uuid::new_v4()
        ));
        let store = ModelAvailabilityStore::new(&dir);
        let gateway = ScheduledModelGateway::new(Arc::new(ProbeGateway::default()))
            .with_availability(store.clone());
        let route = ModelRoute {
            provider: "ark".into(),
            base_url: "https://ark.cn-beijing.volces.com/api/v3".into(),
            model: "doubao-seedream-5-0-flash-260915".into(),
            api_key_env: None,
            timeout_secs: 30,
            options: serde_json::json!({}),
        };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            ModelGateway::chat(&gateway, &route, "ok", 10)
                .await
                .unwrap();
        });
        assert_eq!(
            store
                .snapshot(&route.provider, Some(&route.base_url), &route.model)
                .map(|item| item.available),
            Some(true)
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
