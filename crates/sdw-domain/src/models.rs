//! 本地模型清单：哪些文件、多大、从哪下、怎么校验。
//!
//! 这里只有纯规则：清单校验、preset 过滤、下载地址拼接。读写文件、联网下载
//! 在应用层/适配层完成。清单来源是 `config/models.lock.yaml`（v1 的部署清单）。

use std::path::Component;

use serde::{Deserialize, Serialize};

use crate::error::DomainError;

/// 单个来源（ModelScope / Hugging Face）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSource {
    pub repo: String,
    pub path: String,
    #[serde(default = "default_revision")]
    pub revision: String,
}

fn default_revision() -> String {
    "master".into()
}

/// 清单里的一个模型文件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFile {
    pub id: String,
    #[serde(default)]
    pub title: String,
    /// 相对模型根目录的目标路径；绝对路径和 `..` 一律拒绝。
    pub target: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub presets: Vec<String>,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub modelscope: Option<ModelSource>,
    #[serde(default)]
    pub huggingface: Option<ModelSource>,
}

/// 整个清单。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelManifest {
    pub version: u32,
    #[serde(default)]
    pub models: Vec<ModelFile>,
}

/// 下载优先站。默认 ModelScope，可用 `SDW_MODEL_MIRROR=hf` 改成 hf-mirror 优先。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mirror {
    ModelScope,
    HfMirror,
}

impl Mirror {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "modelscope" | "ms" => Some(Self::ModelScope),
            "hf" | "hf-mirror" | "huggingface" => Some(Self::HfMirror),
            _ => None,
        }
    }
}

impl Default for Mirror {
    fn default() -> Self {
        Self::ModelScope
    }
}

impl ModelManifest {
    /// 校验：id 唯一、目标路径安全、体积/来源/sha 合法。
    pub fn validate(&self) -> Result<(), DomainError> {
        if self.models.is_empty() {
            return Err(DomainError::validation("模型清单为空"));
        }
        let mut seen = std::collections::BTreeSet::new();
        for model in &self.models {
            if model.id.trim().is_empty() {
                return Err(DomainError::validation("模型 id 不能为空"));
            }
            if !seen.insert(model.id.as_str()) {
                return Err(DomainError::validation(format!(
                    "模型 id 重复：{}",
                    model.id
                )));
            }
            validate_target(&model.id, &model.target)?;
            if model.size_bytes == 0 {
                return Err(DomainError::validation(format!(
                    "{} 缺少体积信息",
                    model.id
                )));
            }
            if model.modelscope.is_none() && model.huggingface.is_none() {
                return Err(DomainError::validation(format!(
                    "{} 缺少 modelscope 与 huggingface 两个来源",
                    model.id
                )));
            }
            if !model.sha256.trim().is_empty() && !is_sha256(&model.sha256) {
                return Err(DomainError::validation(format!(
                    "{} 的 sha256 不是 64 位十六进制",
                    model.id
                )));
            }
            for source in [model.modelscope.as_ref(), model.huggingface.as_ref()]
                .into_iter()
                .flatten()
            {
                if source.repo.trim().is_empty() || source.path.trim().is_empty() {
                    return Err(DomainError::validation(format!(
                        "{} 的来源缺少 repo/path",
                        model.id
                    )));
                }
            }
        }
        Ok(())
    }

    /// 按 preset 过滤；`all` 或空表示全部。
    pub fn select(&self, preset: &str) -> Vec<ModelFile> {
        if preset.trim().is_empty() || preset == "all" {
            return self.models.clone();
        }
        self.models
            .iter()
            .filter(|model| model.presets.iter().any(|value| value == preset))
            .cloned()
            .collect()
    }

    pub fn find(&self, id: &str) -> Option<&ModelFile> {
        self.models.iter().find(|model| model.id == id)
    }

    pub fn total_bytes(&self, preset: &str) -> u64 {
        self.select(preset)
            .iter()
            .map(|model| model.size_bytes)
            .sum()
    }
}

/// 目标路径必须是相对路径，且不能包含 `..` / 根组件 / Windows 盘符。
pub fn validate_target(id: &str, target: &str) -> Result<(), DomainError> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err(DomainError::validation(format!("{id} 的目标路径为空")));
    }
    // 清单统一用 `/`；反斜杠和盘符在 Windows 上会变成另一条路径，直接拒绝。
    if trimmed.contains('\\') || trimmed.contains(':') {
        return Err(DomainError::validation(format!(
            "{id} 的目标路径不合法：{trimmed}"
        )));
    }
    let path = std::path::Path::new(trimmed);
    if path.is_absolute() {
        return Err(DomainError::validation(format!(
            "{id} 的目标路径不能用绝对路径：{trimmed}"
        )));
    }
    for component in path.components() {
        match component {
            Component::Normal(_) => {}
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => {
                return Err(DomainError::validation(format!(
                    "{id} 的目标路径不合法：{trimmed}"
                )))
            }
        }
    }
    Ok(())
}

pub fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// 按优先站拼下载地址；缺失的来源自动跳过。
pub fn download_urls(model: &ModelFile, first: Mirror) -> Vec<String> {
    let modelscope = model.modelscope.as_ref().map(|source| {
        format!(
            "https://modelscope.cn/models/{}/resolve/{}/{}",
            source.repo,
            if source.revision.trim().is_empty() {
                "master"
            } else {
                source.revision.trim()
            },
            source.path
        )
    });
    let huggingface = model.huggingface.as_ref().map(|source| {
        format!(
            "https://hf-mirror.com/{}/resolve/{}/{}",
            source.repo,
            if source.revision.trim().is_empty() {
                "main"
            } else {
                source.revision.trim()
            },
            source.path
        )
    });
    match first {
        Mirror::ModelScope => [modelscope, huggingface].into_iter().flatten().collect(),
        Mirror::HfMirror => [huggingface, modelscope].into_iter().flatten().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, target: &str) -> ModelFile {
        ModelFile {
            id: id.into(),
            title: id.into(),
            target: target.into(),
            size_bytes: 10,
            sha256: String::new(),
            presets: vec!["h3".into()],
            license: String::new(),
            modelscope: Some(ModelSource {
                repo: "Comfy-Org/MiniMax-H3".into(),
                path: target.into(),
                revision: "master".into(),
            }),
            huggingface: Some(ModelSource {
                repo: "Comfy-Org/MiniMax-H3".into(),
                path: target.into(),
                revision: "main".into(),
            }),
        }
    }

    fn manifest(models: Vec<ModelFile>) -> ModelManifest {
        ModelManifest { version: 1, models }
    }

    #[test]
    fn rejects_duplicate_id() {
        let error = manifest(vec![model("a", "a.bin"), model("a", "b.bin")])
            .validate()
            .unwrap_err();
        assert!(error.to_string().contains("重复"), "{error}");
    }

    #[test]
    fn rejects_unsafe_targets() {
        for target in [
            "/etc/passwd",
            "../a.bin",
            "a/../../b.bin",
            "C:/a.bin",
            "./a.bin",
        ] {
            let error = manifest(vec![model("a", target)]).validate().unwrap_err();
            assert!(
                error.to_string().contains("不合法") || error.to_string().contains("绝对"),
                "{target} -> {error}"
            );
        }
        assert!(manifest(vec![model("a", "diffusion_models/a.safetensors")])
            .validate()
            .is_ok());
    }

    #[test]
    fn presets_filter_and_all() {
        let mut second = model("b", "b.bin");
        second.presets = vec!["svg".into()];
        let manifest = manifest(vec![model("a", "a.bin"), second]);
        assert_eq!(manifest.select("h3").len(), 1);
        assert_eq!(manifest.select("svg")[0].id, "b");
        assert_eq!(manifest.select("all").len(), 2);
        assert_eq!(manifest.select("").len(), 2);
        assert!(manifest.select("none").is_empty());
        assert_eq!(manifest.total_bytes("h3"), 10);
    }

    #[test]
    fn urls_prefer_modelscope_then_hf() {
        let model = model("a", "diffusion_models/a.safetensors");
        let urls = download_urls(&model, Mirror::ModelScope);
        assert_eq!(urls.len(), 2);
        assert_eq!(
            urls[0],
            "https://modelscope.cn/models/Comfy-Org/MiniMax-H3/resolve/master/diffusion_models/a.safetensors"
        );
        assert_eq!(
            urls[1],
            "https://hf-mirror.com/Comfy-Org/MiniMax-H3/resolve/main/diffusion_models/a.safetensors"
        );
        let hf_first = download_urls(&model, Mirror::HfMirror);
        assert!(hf_first[0].starts_with("https://hf-mirror.com/"));
        assert!(hf_first[1].starts_with("https://modelscope.cn/"));
    }

    #[test]
    fn missing_source_is_skipped() {
        let mut model = model("a", "a.bin");
        model.modelscope = None;
        let urls = download_urls(&model, Mirror::ModelScope);
        assert_eq!(urls.len(), 1);
        assert!(urls[0].starts_with("https://hf-mirror.com/"));
    }

    #[test]
    fn sha256_shape() {
        assert!(is_sha256(&"a".repeat(64)));
        assert!(!is_sha256("a"));
        assert!(!is_sha256(&"z".repeat(64)));
    }

    #[test]
    fn mirror_parsing() {
        assert_eq!(Mirror::parse("modelscope"), Some(Mirror::ModelScope));
        assert_eq!(Mirror::parse("hf"), Some(Mirror::HfMirror));
        assert_eq!(Mirror::parse(" HF-Mirror "), Some(Mirror::HfMirror));
        assert_eq!(Mirror::parse(""), Some(Mirror::ModelScope));
        assert_eq!(Mirror::parse("ftp"), None);
    }
}
