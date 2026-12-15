//! 提示词编译用例。纯函数在 domain，这里只提供应用层入口。

use sdw_domain::prompt::{compile, PromptPlan, PromptRequest};

use crate::error::AppError;

#[derive(Default)]
pub struct PromptService;

impl PromptService {
    pub fn new() -> Self {
        Self
    }

    pub fn compile(&self, request: &PromptRequest) -> Result<PromptPlan, AppError> {
        Ok(compile(request)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_domain::prompt::{PromptLanguage, PromptProvider};

    #[test]
    fn service_delegates_to_domain_compiler() {
        let svc = PromptService::new();
        let plan = svc
            .compile(&PromptRequest {
                provider: PromptProvider::Generic,
                language: PromptLanguage::En,
                subject: "a cat".into(),
                action: String::new(),
                camera: String::new(),
                lighting: String::new(),
                mood: String::new(),
                location: String::new(),
                style: String::new(),
                characters: vec![],
                dialogue: vec![],
                negative: vec![],
                duration_ms: None,
                aspect_ratio: String::new(),
                max_chars: None,
            })
            .unwrap();
        assert!(plan.positive.contains("a cat"));
    }

    #[test]
    fn blank_subject_is_error() {
        let svc = PromptService::new();
        let err = svc
            .compile(&PromptRequest {
                provider: PromptProvider::Generic,
                language: PromptLanguage::En,
                subject: " ".into(),
                action: String::new(),
                camera: String::new(),
                lighting: String::new(),
                mood: String::new(),
                location: String::new(),
                style: String::new(),
                characters: vec![],
                dialogue: vec![],
                negative: vec![],
                duration_ms: None,
                aspect_ratio: String::new(),
                max_chars: None,
            })
            .unwrap_err();
        assert!(matches!(err, AppError::Domain(_)));
    }
}
