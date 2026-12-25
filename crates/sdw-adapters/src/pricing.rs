//! 程序侧价格表与文本估价。
//!
//! 数只来自 `config/pricing.yaml`（或编译时嵌入的同一份文件）。这里不接受
//! 调用方传价格，也不接受模型给出的金额；查不到就按保守默认价并要求确认。

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Deserialize;

use sdw_app::ports::{CostEstimator, MediaCostInput, ModelRoute};
use sdw_domain::cost::{CostConfidence, CostEstimate, CostItem};
use sdw_domain::job::JobKind;

const EMBEDDED_PRICING: &str = include_str!("../../../config/pricing.yaml");
const FALLBACK_TOTAL_CNY: f64 = 0.02;
const DEFAULT_THRESHOLD_CNY: f64 = 1.0;

#[derive(Debug, Clone, Deserialize, Default)]
struct PriceTable {
    #[serde(default)]
    version: i64,
    #[serde(default)]
    currency: String,
    #[serde(default)]
    updated_at: String,
    #[serde(default)]
    providers: BTreeMap<String, ProviderPrice>,
    #[serde(default)]
    confirmation: Confirmation,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct Confirmation {
    #[serde(default)]
    threshold_cny: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct ProviderPrice {
    #[serde(default)]
    default_models: BTreeMap<String, String>,
    #[serde(default)]
    text: BTreeMap<String, TextPrice>,
    #[serde(default)]
    image: BTreeMap<String, ImagePrice>,
    #[serde(default)]
    video: BTreeMap<String, VideoPrice>,
    #[serde(default)]
    audio: BTreeMap<String, AudioPrice>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct AudioPrice {
    /// 元 / 分钟；<=0 视为无效。
    #[serde(default)]
    per_minute: f64,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct TextPrice {
    #[serde(default)]
    tiers: Vec<TextTier>,
    #[serde(default)]
    peak: Option<TokenRates>,
    #[serde(default)]
    off_peak: Option<TokenRates>,
    #[serde(default)]
    input: Option<f64>,
    #[serde(default)]
    cached_input: Option<f64>,
    #[serde(default)]
    output: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
struct TextTier {
    #[serde(default)]
    max_input: Option<u64>,
    input: f64,
    #[serde(default)]
    cached_input: Option<f64>,
    output: f64,
}

#[derive(Debug, Clone, Deserialize)]
struct TokenRates {
    input: f64,
    #[serde(default)]
    cached_input: Option<f64>,
    output: f64,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct ImagePrice {
    #[serde(default)]
    output: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "billing", rename_all = "snake_case")]
enum VideoPrice {
    Fixed { prices: Vec<FixedVideo> },
    PerSecond { output: BTreeMap<String, f64> },
    VideoTokens { token_price: f64 },
}

#[derive(Debug, Clone, Deserialize)]
struct FixedVideo {
    resolution: String,
    seconds: f64,
    cny: f64,
}

pub struct PricingEstimator {
    table: PriceTable,
    threshold: f64,
    source: String,
}

impl PricingEstimator {
    /// 优先读 `SDW_PRICING` / `config/pricing.yaml`；失败时回退到嵌入版本。
    pub fn load() -> Self {
        let path = std::env::var("SDW_PRICING")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("config/pricing.yaml"));
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(estimator) = Self::from_yaml(&text, format!("file:{}", path.display())) {
                return estimator;
            }
        }
        Self::from_yaml(EMBEDDED_PRICING, "embedded").unwrap_or_else(|_| Self::empty("embedded"))
    }

    pub fn from_yaml(text: &str, source: impl Into<String>) -> Result<Self, String> {
        let table: PriceTable =
            serde_yaml::from_str(text).map_err(|e| format!("价格表解析失败: {e}"))?;
        Ok(Self::from_table(table, source.into()))
    }

    fn empty(source: impl Into<String>) -> Self {
        Self {
            table: PriceTable::default(),
            threshold: DEFAULT_THRESHOLD_CNY,
            source: source.into(),
        }
    }

    fn from_table(table: PriceTable, source: String) -> Self {
        let threshold = table
            .confirmation
            .threshold_cny
            .filter(|value| *value >= 0.0)
            .unwrap_or(DEFAULT_THRESHOLD_CNY);
        Self {
            table,
            threshold,
            source,
        }
    }

    fn source_label(&self) -> String {
        let currency_version = format!("v{} {}", self.table.version, self.table.updated_at);
        format!("{} {}", self.source, currency_version.trim())
    }

    fn currency(&self) -> &str {
        if self.table.currency.is_empty() {
            "CNY"
        } else {
            &self.table.currency
        }
    }

    fn estimate_audio(&self, route: &ModelRoute, input: MediaCostInput) -> CostEstimate {
        let minutes = (input.duration_s.max(0.1) / 60.0).max(0.1);
        let Some((matched, price)) = self.find_audio_price(&route.provider, &route.model) else {
            return CostEstimate::fallback(
                format!("{} 语音转写", route.model),
                (0.1 * minutes).max(0.1),
                format!(
                    "价格表没有 {}/{} 的音频价格，按 0.10 元/分钟保守估算",
                    route.provider, route.model
                ),
            );
        };
        let exact = is_exact_provider(&route.provider, &matched);
        if price.per_minute <= 0.0 {
            return CostEstimate::fallback(
                format!("{} 语音转写", route.model),
                (0.1 * minutes).max(0.1),
                format!(
                    "价格表里 {} 的音频单价无效，按 0.10 元/分钟保守估算",
                    route.model
                ),
            );
        }
        let confidence = if exact {
            CostConfidence::Official
        } else {
            CostConfidence::Estimated
        };
        let total = minutes * price.per_minute;
        CostEstimate::from_items(
            self.currency(),
            confidence,
            self.source_label(),
            Some(format!(
                "按 {minutes:.2} 分钟 × {:.2} 元/分钟估算",
                price.per_minute
            )),
            vec![CostItem::new(
                format!("{} 语音转写", route.model),
                minutes,
                "分钟",
                price.per_minute,
                total,
            )],
        )
    }

    fn estimate_image(&self, route: &ModelRoute, input: MediaCostInput) -> CostEstimate {
        let count = input.count.max(1) as f64;
        let Some((matched, price)) = self.find_image_price(&route.provider, &route.model) else {
            return CostEstimate::fallback(
                format!("{} 图片", route.model),
                0.2 * count,
                format!(
                    "价格表没有 {}/{}，按 0.20 元/张保守估算",
                    route.provider, route.model
                ),
            );
        };
        let exact = is_exact_provider(&route.provider, &matched);
        if price.output <= 0.0 {
            return CostEstimate::fallback(
                format!("{} 图片", route.model),
                0.2 * count,
                format!(
                    "价格表里 {} 的图片单价无效，按 0.20 元/张保守估算",
                    route.model
                ),
            );
        }
        let confidence = if exact {
            CostConfidence::Official
        } else {
            CostConfidence::Estimated
        };
        let total = count * price.output;
        let note = if exact {
            format!("按 {count:.0} 张 × {:.2} 元/张估算", price.output)
        } else {
            format!("价格表没有该供应商，按模型名匹配到 {matched} 的刊例价")
        };
        CostEstimate::from_items(
            self.currency(),
            confidence,
            self.source_label(),
            Some(note),
            vec![CostItem::new(
                format!("{} 图片", route.model),
                count,
                "张",
                price.output,
                total,
            )],
        )
    }

    fn estimate_video(&self, route: &ModelRoute, input: MediaCostInput) -> CostEstimate {
        let count = input.count.max(1) as f64;
        let seconds = input.duration_s.max(0.1);
        let resolution = resolution_of(input.width, input.height);
        let Some((matched, price)) = self.find_video_price(&route.provider, &route.model) else {
            return CostEstimate::fallback(
                format!("{} 视频", route.model),
                3.0 * count,
                format!(
                    "价格表没有 {}/{}，按 3.00 元/条保守估算",
                    route.provider, route.model
                ),
            );
        };
        let exact = is_exact_provider(&route.provider, &matched);

        match price {
            VideoPrice::Fixed { prices } => {
                let chosen = prices
                    .iter()
                    .min_by(|a, b| {
                        let da = (a.seconds - seconds).abs()
                            + if a.resolution == resolution {
                                0.0
                            } else {
                                100.0
                            };
                        let db = (b.seconds - seconds).abs()
                            + if b.resolution == resolution {
                                0.0
                            } else {
                                100.0
                            };
                        da.total_cmp(&db)
                    })
                    .cloned()
                    .unwrap_or(FixedVideo {
                        resolution: resolution.clone(),
                        seconds,
                        cny: 3.0,
                    });
                let exact_tier =
                    chosen.resolution == resolution && (chosen.seconds - seconds).abs() <= 0.51;
                if chosen.cny <= 0.0 {
                    return CostEstimate::fallback(
                        format!("{} 视频", route.model),
                        3.0 * count,
                        format!(
                            "价格表里 {} 的视频单价无效，按 3.00 元/条保守估算",
                            route.model
                        ),
                    );
                }
                let confidence = if exact && exact_tier {
                    CostConfidence::Official
                } else {
                    CostConfidence::Estimated
                };
                let note = if exact_tier {
                    format!("按 {resolution} {:.0}s 档位估算", chosen.seconds)
                } else {
                    format!(
                        "按最接近的 {} {:.0}s 档位估算",
                        chosen.resolution, chosen.seconds
                    )
                };
                CostEstimate::from_items(
                    self.currency(),
                    confidence,
                    self.source_label(),
                    Some(note),
                    vec![CostItem::new(
                        format!("{} 视频", route.model),
                        count,
                        "条",
                        chosen.cny,
                        count * chosen.cny,
                    )],
                )
            }
            VideoPrice::PerSecond { output } => {
                let (rate, exact_res) = match output.get(&resolution) {
                    Some(rate) => (*rate, true),
                    None => (
                        output
                            .values()
                            .copied()
                            .max_by(f64::total_cmp)
                            .unwrap_or(3.0),
                        false,
                    ),
                };
                let confidence = if exact && exact_res {
                    CostConfidence::Official
                } else {
                    CostConfidence::Estimated
                };
                if rate <= 0.0 {
                    return CostEstimate::fallback(
                        format!("{} 视频", route.model),
                        3.0 * count,
                        format!(
                            "价格表里 {} 的每秒单价无效，按 3.00 元/条保守估算",
                            route.model
                        ),
                    );
                }
                let quantity = count * seconds;
                CostEstimate::from_items(
                    self.currency(),
                    confidence,
                    self.source_label(),
                    Some(format!(
                        "按 {resolution} {seconds:.2}s × {rate:.2} 元/秒估算"
                    )),
                    vec![CostItem::new(
                        format!("{} 视频", route.model),
                        quantity,
                        "秒",
                        rate,
                        quantity * rate,
                    )],
                )
            }
            VideoPrice::VideoTokens { token_price } => {
                let width = input.width.max(1) as f64;
                let height = input.height.max(1) as f64;
                let fps = input.fps.max(1) as f64;
                let tokens = seconds * width * height * fps / 1024.0;
                let quantity = count * tokens;
                let confidence = if exact {
                    CostConfidence::Official
                } else {
                    CostConfidence::Estimated
                };
                if *token_price <= 0.0 {
                    return CostEstimate::fallback(
                        format!("{} 视频", route.model),
                        3.0 * count,
                        format!(
                            "价格表里 {} 的 token 单价无效，按 3.00 元/条保守估算",
                            route.model
                        ),
                    );
                }
                CostEstimate::from_items(
                    self.currency(),
                    confidence,
                    self.source_label(),
                    Some(format!(
                        "按官网公式：{seconds:.2}s × {width:.0}×{height:.0}×{fps:.0}fps/1024 ≈ {tokens:.0} tokens/条"
                    )),
                    vec![CostItem::new(
                        format!("{} 视频", route.model),
                        quantity,
                        "video token",
                        *token_price,
                        quantity * *token_price / 1_000_000.0,
                    )],
                )
            }
        }
    }

    fn find_price(&self, provider: &str, model: &str) -> Option<(String, &TextPrice)> {
        let pid = normalize_provider(provider);
        if let Some(price) = self
            .table
            .providers
            .get(&pid)
            .and_then(|entry| entry.text.get(model))
        {
            return Some((pid, price));
        }
        // 配置里的 provider 往往是 openai_compatible，但模型名在价格表里
        // 属于具体供应商；按模型名匹配，并标记为 estimated。
        for (id, entry) in &self.table.providers {
            if let Some(price) = entry.text.get(model) {
                return Some((id.clone(), price));
            }
        }
        None
    }

    fn find_audio_price(&self, provider: &str, model: &str) -> Option<(String, &AudioPrice)> {
        let normalized = normalize_provider(provider);
        if let Some(price) = self
            .table
            .providers
            .get(&normalized)
            .and_then(|entry| entry.audio.get(model))
        {
            return Some((normalized, price));
        }
        for (id, entry) in &self.table.providers {
            if let Some(price) = entry.audio.get(model) {
                return Some((id.clone(), price));
            }
        }
        None
    }

    fn find_image_price(&self, provider: &str, model: &str) -> Option<(String, &ImagePrice)> {
        let pid = normalize_provider(provider);
        if let Some(price) = self
            .table
            .providers
            .get(&pid)
            .and_then(|entry| entry.image.get(model))
        {
            return Some((pid, price));
        }
        for (id, entry) in &self.table.providers {
            if let Some(price) = entry.image.get(model) {
                return Some((id.clone(), price));
            }
        }
        None
    }

    fn find_video_price(&self, provider: &str, model: &str) -> Option<(String, &VideoPrice)> {
        let pid = normalize_provider(provider);
        if let Some(price) = self
            .table
            .providers
            .get(&pid)
            .and_then(|entry| entry.video.get(model))
        {
            return Some((pid, price));
        }
        for (id, entry) in &self.table.providers {
            if let Some(price) = entry.video.get(model) {
                return Some((id.clone(), price));
            }
        }
        None
    }
}

impl CostEstimator for PricingEstimator {
    fn estimate_text(
        &self,
        route: &ModelRoute,
        prompt_chars: usize,
        max_output_tokens: u64,
    ) -> CostEstimate {
        let model = route.model.trim();
        let Some((matched_provider, price)) = self.find_price(&route.provider, model) else {
            let default_model = self
                .table
                .providers
                .get(&normalize_provider(&route.provider))
                .and_then(|entry| entry.default_models.get("text"))
                .map(String::as_str)
                .unwrap_or("未知模型");
            return CostEstimate::fallback(
                format!("{default_model} 单次调用"),
                FALLBACK_TOTAL_CNY,
                format!(
                    "价格表没有 {}/{}，按保守默认价 {FALLBACK_TOTAL_CNY:.2} 元估算",
                    route.provider, route.model
                ),
            );
        };

        let in_tokens = ((prompt_chars as f64 / 2.0).ceil() + 200.0).max(1.0);
        let out_tokens = max_output_tokens.max(1) as f64;
        let (input_price, output_price, cached) = text_rates(price, in_tokens as u64);
        let input_subtotal = in_tokens / 1_000_000.0 * input_price;
        let output_subtotal = out_tokens / 1_000_000.0 * output_price;

        let exact = is_exact_provider(&route.provider, &matched_provider);
        let confidence = if exact {
            CostConfidence::Official
        } else {
            CostConfidence::Estimated
        };

        let mut note = if exact {
            format!("按输入约 {in_tokens:.0} tokens、输出上限 {out_tokens:.0} tokens 估算")
        } else {
            format!(
                "价格表没有 {}/{}，按模型名匹配到 {matched_provider} 的刊例价",
                route.provider, route.model
            )
        };
        if cached.unwrap_or(0.0) > 0.0 {
            note.push_str("；未计入缓存命中折扣");
        }

        CostEstimate::from_items(
            self.currency(),
            confidence,
            self.source_label(),
            Some(note),
            vec![
                CostItem::new(
                    format!("{model} 输入"),
                    in_tokens,
                    "token",
                    input_price,
                    input_subtotal,
                ),
                CostItem::new(
                    format!("{model} 输出（上限）"),
                    out_tokens,
                    "token",
                    output_price,
                    output_subtotal,
                ),
            ],
        )
    }

    fn estimate_media(&self, route: &ModelRoute, input: MediaCostInput) -> CostEstimate {
        match input.kind {
            JobKind::Image => self.estimate_image(route, input),
            JobKind::Video => self.estimate_video(route, input),
            JobKind::Audio | JobKind::Asr => self.estimate_audio(route, input),
            _ => CostEstimate::free("非媒体作业"),
        }
    }

    fn threshold_cny(&self) -> f64 {
        self.threshold
    }

    fn actual_text_cost(
        &self,
        route: &ModelRoute,
        prompt_tokens: u64,
        completion_tokens: u64,
    ) -> Option<f64> {
        let (_, price) = self.find_price(&route.provider, route.model.trim())?;
        let (input_price, output_price, _) = text_rates(price, prompt_tokens);
        let total = prompt_tokens as f64 / 1_000_000.0 * input_price
            + completion_tokens as f64 / 1_000_000.0 * output_price;
        Some(sdw_domain::cost::round4(total))
    }
}

fn normalize_provider(provider: &str) -> String {
    let trimmed = provider
        .trim()
        .trim_start_matches("api:")
        .trim_start_matches("cloud:")
        .to_ascii_lowercase();
    crate::provider_catalog::normalize_provider_alias(&trimmed)
        .unwrap_or(&trimmed)
        .to_string()
}

fn is_exact_provider(configured: &str, matched: &str) -> bool {
    normalize_provider(configured) == matched || configured.trim().eq_ignore_ascii_case(matched)
}

fn resolution_of(_width: u32, height: u32) -> String {
    if height >= 1900 {
        "2K"
    } else if height >= 1000 {
        "1080P"
    } else if height >= 700 {
        "768P"
    } else {
        "480P"
    }
    .to_string()
}

fn text_rates(price: &TextPrice, in_tokens: u64) -> (f64, f64, Option<f64>) {
    if let Some(rate) = &price.peak {
        return (rate.input, rate.output, rate.cached_input);
    }
    if let Some(rate) = &price.off_peak {
        return (rate.input, rate.output, rate.cached_input);
    }
    if let Some(tier) = price
        .tiers
        .iter()
        .find(|tier| tier.max_input.map(|max| in_tokens <= max).unwrap_or(true))
    {
        return (tier.input, tier.output, tier.cached_input);
    }
    (
        price.input.unwrap_or(0.02),
        price.output.unwrap_or(0.02),
        price.cached_input,
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn route(provider: &str, model: &str) -> ModelRoute {
        ModelRoute {
            provider: provider.into(),
            base_url: "https://api.example.com/v1".into(),
            model: model.into(),
            api_key_env: None,
            timeout_secs: 30,
            options: json!({}),
        }
    }

    #[test]
    fn embedded_table_parses_and_threshold_is_loaded() {
        let estimator = PricingEstimator::load();
        assert_eq!(estimator.threshold_cny(), 1.0);
        assert!(estimator.table.providers.contains_key("deepseek"));
        assert!(estimator.table.providers.contains_key("minimax"));
        assert!(!estimator.source_label().is_empty());
    }

    #[test]
    fn exact_text_price_is_official() {
        let estimator = PricingEstimator::load();
        // 1000 字 ≈ 700 tokens；输出上限 1000 tokens。
        let estimate = estimator.estimate_text(&route("deepseek", "deepseek-chat"), 1000, 1000);
        assert_eq!(estimate.confidence, CostConfidence::Official);
        assert_eq!(estimate.total, 0.0094);
        assert_eq!(estimate.currency, "CNY");
        assert_eq!(estimate.items.len(), 2);
        assert!(estimate.note.as_deref().unwrap().contains("1000"));
    }

    #[test]
    fn openai_compatible_provider_falls_back_to_model_name_match() {
        let estimator = PricingEstimator::load();
        let estimate =
            estimator.estimate_text(&route("openai_compatible", "deepseek-chat"), 1000, 1000);
        assert_eq!(estimate.confidence, CostConfidence::Estimated);
        assert_eq!(estimate.total, 0.0094);
        assert!(estimate.note.as_deref().unwrap().contains("deepseek"));
    }

    #[test]
    fn unknown_model_is_conservative_and_always_confirms() {
        let estimator = PricingEstimator::load();
        let estimate =
            estimator.estimate_text(&route("openai_compatible", "not-in-table"), 100, 100);
        assert_eq!(estimate.confidence, CostConfidence::Fallback);
        assert_eq!(estimate.total, FALLBACK_TOTAL_CNY);
        assert!(estimate.needs_confirmation(1000.0));
    }

    #[test]
    fn custom_threshold_parses_from_yaml() {
        let estimator = PricingEstimator::from_yaml(
            "version: 1\ncurrency: CNY\nconfirmation:\n  threshold_cny: 0\n",
            "test",
        )
        .unwrap();
        assert_eq!(estimator.threshold_cny(), 0.0);
        let estimate = estimator.estimate_text(&route("x", "y"), 1, 1);
        assert!(estimate.needs_confirmation(estimator.threshold_cny()));
    }

    fn media(
        kind: JobKind,
        count: u64,
        duration_s: f64,
        width: u32,
        height: u32,
        fps: u32,
    ) -> MediaCostInput {
        MediaCostInput {
            kind,
            count,
            duration_s,
            width,
            height,
            fps,
        }
    }

    #[test]
    fn image_price_is_official_and_multiplies_count() {
        let estimator = PricingEstimator::load();
        let estimate = estimator.estimate_media(
            &route("ark", "doubao-seedream-5-0-flash-260915"),
            media(JobKind::Image, 3, 0.0, 1024, 1024, 24),
        );
        assert_eq!(estimate.confidence, CostConfidence::Official);
        assert_eq!(estimate.total, 0.36);

        for (provider, model, expected) in [
            ("ark", "doubao-seedream-5-5-261028", 0.13),
            ("ark", "doubao-seedream-5-0-pro-260628", 0.30),
            ("ark", "doubao-seedream-4-0-20260415", 0.20),
            ("ark", "doubao-seedream-4-0-260415", 0.20),
            ("bailian", "qwen-image-2.0", 0.20),
            ("bailian", "qwen-image-3.0-pro", 0.50),
        ] {
            let estimate = estimator.estimate_media(
                &route(provider, model),
                media(JobKind::Image, 1, 0.0, 1024, 1024, 24),
            );
            assert_eq!(estimate.confidence, CostConfidence::Official, "{model}");
            assert_eq!(estimate.total, expected, "{model}");
        }
    }

    #[test]
    fn image_model_name_match_is_estimated() {
        let estimator = PricingEstimator::load();
        let estimate = estimator.estimate_media(
            &route("openai_compatible", "doubao-seedream-5-0-flash-260915"),
            media(JobKind::Image, 1, 0.0, 1024, 1024, 24),
        );
        assert_eq!(estimate.confidence, CostConfidence::Estimated);
        assert_eq!(estimate.total, 0.12);
    }

    #[test]
    fn video_fixed_and_per_second_prices() {
        let estimator = PricingEstimator::load();
        let fixed = estimator.estimate_media(
            &route("minimax", "MiniMax-Hailuo-2.3-Fast"),
            media(JobKind::Video, 1, 6.0, 1280, 720, 24),
        );
        assert_eq!(fixed.confidence, CostConfidence::Official);
        assert_eq!(fixed.total, 1.35);

        let per_second = estimator.estimate_media(
            &route("minimax", "MiniMax-H3"),
            media(JobKind::Video, 1, 6.0, 1280, 720, 24),
        );
        assert_eq!(per_second.confidence, CostConfidence::Official);
        assert_eq!(per_second.total, 3.0);
    }

    #[test]
    fn video_tokens_follow_official_formula() {
        let estimator = PricingEstimator::load();
        let estimate = estimator.estimate_media(
            &route("ark", "doubao-seedance-2-0-fast-260128"),
            media(JobKind::Video, 1, 5.0, 1280, 720, 24),
        );
        assert_eq!(estimate.confidence, CostConfidence::Official);
        assert!((estimate.total - 3.996).abs() < 0.01, "{estimate:?}");
    }

    #[test]
    fn audio_uses_per_minute_or_conservative_fallback() {
        let estimator = PricingEstimator::from_yaml(
            r#"
currency: CNY
providers:
  custom:
    audio:
      whisper-1:
        per_minute: 0.5
"#,
            "test",
        )
        .unwrap();
        let input = media(JobKind::Asr, 1, 120.0, 0, 0, 0);
        let estimate = estimator.estimate_media(&route("custom", "whisper-1"), input);
        assert_eq!(estimate.total, 1.0);
        assert_eq!(estimate.confidence, CostConfidence::Official);

        let unknown = estimator.estimate_media(&route("nope", "unknown-asr"), input);
        assert_eq!(unknown.confidence, CostConfidence::Fallback);
        assert!(unknown.needs_confirmation(999.0));
        assert!(unknown.total > 0.0);
    }

    #[test]
    fn unknown_media_uses_conservative_prices() {
        let estimator = PricingEstimator::load();
        let image = estimator.estimate_media(
            &route("openai_compatible", "unknown-image"),
            media(JobKind::Image, 2, 0.0, 1024, 1024, 24),
        );
        assert_eq!(image.confidence, CostConfidence::Fallback);
        assert_eq!(image.total, 0.4);
        assert!(image.needs_confirmation(1000.0));

        let video = estimator.estimate_media(
            &route("openai_compatible", "unknown-video"),
            media(JobKind::Video, 2, 6.0, 1280, 720, 24),
        );
        assert_eq!(video.confidence, CostConfidence::Fallback);
        assert_eq!(video.total, 6.0);
        assert!(video.needs_confirmation(1000.0));
    }

    #[test]
    fn invalid_yaml_is_an_error() {
        assert!(PricingEstimator::from_yaml("providers: [", "test").is_err());
    }
}
