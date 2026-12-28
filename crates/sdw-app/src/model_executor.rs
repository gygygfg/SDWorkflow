//! 模型执行器：按配置选择模型路由，执行 text / image / video 作业。
//!
//! 安全边界：loopback 本地调用直接执行；云端调用必须经过 `CostService` 的
//! 预算/花费确认，不会静默产生云端费用。

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine as _;
use futures_util::future::join_all;
use serde_json::{json, Map, Value};
use url::Url;

use sdw_domain::character::CharacterInput;
use sdw_domain::ids::{AgentSessionId, AssetId, CharacterId, SlotId};
use sdw_domain::job::{Job, JobKind};
use sdw_domain::project::ProjectCreative;
use sdw_domain::prompt::{
    compile, PromptCharacter, PromptLanguage, PromptProvider, PromptReference, PromptRequest,
};

use crate::character::CharacterService;
use crate::cost::CostService;
use crate::error::AppError;
use crate::job::REVISION_ASSET_ID_KEY;
use crate::library::ResourceCardService;
use crate::ports::{
    AgentRepo, AssetBytes, AssetFileSource, DetectedShots, ExecutorError, FrameExtractor,
    GatewayError, GeneratedAssetSink, ImageEditRequest, JobExecutor, MediaCostInput, MediaRequest,
    ModelGateway, ModelRoute, ModelRouteRequirement, ModelRouteResolver, ProjectRepo, ShotDetector,
    ShotMotionEvidence, ShotMotionHint, UsageStats, UserAskGate,
};
use crate::prompt::{
    extract_prompt_negative_terms, merge_negative_terms, project_context_for_refine,
    prompt_contains_cjk, select_model_prompt_profile, select_prompt_skill,
    validate_profile_parameters, visual_text_guard_terms, NegativePromptMode, PromptDialect,
    PromptRefiner, PromptSkill, PromptTarget, DEFAULT_PROMPT_REFINE_ROUNDS,
    MAX_PROMPT_REFINE_ROUNDS,
};
use crate::review_check::{
    is_auto_check_job, parse_asset_id, REVIEW_CHECK_PROMPT, REVIEW_SAMPLE_INTERVAL_SECS,
};
use crate::styles::{fill_style_model_orders, StyleFamily};

/// 文本作业的输出上限；与花费估价的输出上限一致。
pub const MAX_JOB_OUTPUT_TOKENS: u64 = 4096;

/// 视频逐镜头 VLM 分析默认/最多抽帧数量。
pub const DEFAULT_SHOT_FRAMES: usize = 12;
pub const MAX_SHOT_FRAMES: usize = 60;

/// 白模 JSON 生成输出上限（对象多时 4096 token 容易截断）。
pub const BLOCKOUT_OUTPUT_TOKENS: u64 = 8192;

/// 图生图/图片改写的统一约束：用户编辑要求优先，只改点名的部分，未点名的保持底图。
/// 不能写死“只准改画风/禁止改背景服装”，否则“换背景/换衣服/去掉物体”会直接失效。
const IMAGE_EDIT_INSTRUCTION: &str = "图1是待编辑底图。优先执行用户的编辑要求，只修改编辑要求明确指定的对象、区域、属性或风格；人物与人脸一致性仅次于用户要求：只要画面有人物，就必须保持人物身份、年龄阶段与年龄感、脸型、五官比例、肤色、发型、体型、服装主特征与配饰与底图一致，不要把人物画得更老或更年轻，不要换脸、串脸或改变人物外貌；编辑要求没有提到的姿势动作、表情、构图、机位、景别、主体位置、背景和现有元素尽量保持与底图一致；不要无请求重绘整张图或替换成无关场景，不要添加文字、字幕、水印、签名或边框。";
const IMAGE_EDIT_MASK_INSTRUCTION: &str =
    "本次带局部遮罩：只重绘遮罩选中的区域，遮罩外保持底图不变。";
const IMAGE_EDIT_REFINE_INSTRUCTION_WITH_VISION: &str = "这是图生图/图片改写任务，图1是底图，用户编辑要求是最高优先级。只修改用户明确点名的对象、区域、属性或风格，未点名的身份、姿势、构图、背景和现有元素保持与底图一致。人物与人脸一致性是仅次于用户要求的最高优先级：只要底图有人物，最终提示词开头必须把视觉简报中真实可见的人物身份锚点直接写出来（明确的年龄阶段与年龄感、脸型、五官/眉眼特征、肤色、发型/发色、体型、标志性服装与配饰），并明确保持与底图人物为同一身份；年龄阶段与脸型五官同等重要，除用户明确要求改变外，不得改变年龄阶段与年龄感、脸型五官、发型/发色、肤色、体型、服装主特征或配饰，不要把人物画得更老或更年轻，换背景、换场景、换风格或改镜头都不等于换脸或改变年龄。已提供视觉模型查看底图后的可见内容简报：简报是底图事实依据，可引用其中与本次修改直接相关的可见主体、旧外观或环境来明确修改范围与目标状态，但禁止编造简报没有的人物特征、服装、道具、场景、天气或文字，也不要把与改动无关的整张底图内容逐项复述，更不能据此新增新场景、新服装、新文字、水印或品牌。一次包含多处修改时，用简洁短句逐项写出每一处改动（不要漏项，也不要为每处展开大段材质/光线/画质描写），整段控制在约 150 个汉字以内；最终提示词必须明确写出保持人物身份、年龄阶段与年龄感、脸型五官、发型、体型、表情、姿势、朝向、构图、机位、景别、画幅以及人物在画面中的位置和大小与底图一致，并写明保留底图原有景别和裁切范围、不裁切、不放大、不重排画面。用户要求换背景/换场景时，要写明旧背景环境整体替换为新场景、主体处于新环境中，不要把视觉简报里旧背景的颜色、空旷、无前景等原有状态带入新场景描述；只有用户明确要求保留某个前景或地面时才保留。用户要求换装/替换某件服装时，要写明旧服装被新服装完全替换，写出新服装的类型、颜色、材质与可观察结构（如拉链、绗缝充绒格、立领/连帽），并说明不保留旧服装原有的腰带、纽扣、翻领等款式细节，避免模型只改颜色却保留旧衣服版型；不要猜测或编造底图里用户没提到的其他服饰。";
/// 图生图自动追加的“防漂移”负向词（改变姿势/构图/主体等）只适合走独立
/// negative 字段。没有独立字段的渠道（如方舟 Seedream）把这些抽象词内联进
/// 正向正文会把提示词挤长并被模型理解成画面指令，实测会让 Seedream 裁切放大
/// 画面丢掉全身构图，所以内联前要剔除，只保留文字/边框等具体视觉负向词。
const IMAGE_EDIT_ABSTRACT_NEGATIVE_TERMS: &[&str] = &[
    "无关新场景",
    "改变人物姿势",
    "改变人物朝向",
    "改变构图",
    "改变主体位置",
    "改变背景",
    "改变服装",
    "新增或删除原有物体",
    "改变人物身份",
    "改变人物年龄",
    "人物变老",
    "人物变年轻",
    "改变人脸",
    "换脸",
    "五官变形",
    "人物不一致",
];
const IMAGE_EDIT_REFINE_INSTRUCTION: &str = "这是图生图/图片改写任务，图1是底图，用户编辑要求是最高优先级。只修改用户明确点名的对象、区域、属性或风格，未点名的身份、姿势、构图、背景和现有元素保持与底图一致。人物与人脸一致性是仅次于用户要求的最高优先级：只要底图有人物，必须把“保持图1人物为同一身份，年龄阶段与年龄感、脸型、五官比例、肤色、发型/发色、体型、服装主特征与配饰不变”写在最终提示词最前面；除用户明确要求改变外，不得换脸、改变人物年龄阶段、改变人物身份或外貌，不要把人物画得更老或更年轻，换背景、换场景、换风格或改镜头都不等于换脸；多人画面明确每个人物各自保持原身份。你看不到底图，因此禁止猜测或补充底图里具体有什么人物特征、服装、道具、场景、天气或文字，需要用“底图原人物/原背景/未提及部分保持”指代；不得编造新场景、新服装、新文字、水印或品牌，只把用户的编辑要求改写成清晰、可执行、范围明确的编辑指令，并保留参考图编号与分工。一次包含多处修改时，用简洁短句逐项写出每一处改动（不要漏项，也不要为每处展开大段材质/光线/画质描写），整段控制在约 150 个汉字以内；最终提示词必须明确写出保持人物身份、年龄阶段与年龄感、脸型五官、发型、体型、表情、姿势、朝向、构图、机位、景别、画幅以及人物在画面中的位置和大小与底图一致，并写明保留底图原有景别和裁切范围、不裁切、不放大、不重排画面。用户要求换背景/换场景时，要写明旧背景环境（天空、远景建筑、人物周围地面与前景环境）整体替换为新场景、主体处于新环境中；只有用户明确要求保留某个前景或地面时才保留。用户要求换装/替换某件服装时，要写明旧服装被新服装完全替换，写出新服装的类型、颜色、材质与可观察结构（如拉链、绗缝充绒格、立领/连帽），并说明不保留旧服装原有的腰带、纽扣、翻领等款式细节，避免模型只改颜色却保留旧衣服版型；不要猜测或编造底图里用户没提到的其他服饰。";
/// qwen-image-2.0（非 pro）的图片编辑对长提示词很敏感：提示词过长会把人物转身、
/// 重新构图或丢掉原有元素（实测换装场景从侧身回头变成正面半身并丢失脚边的猫）。
/// 只让优化器输出短而聚焦的编辑指令；pro / 3.0 系列不受此限制。
const IMAGE_EDIT_REFINE_CONCISE_QWEN20: &str = "目标模型 qwen-image-2.0 的图片编辑对长提示词非常敏感：提示词一长就容易改掉人物姿势/朝向、重排构图或丢掉原图元素。最终提示词必须简短聚焦，控制在约 100 个汉字以内，只写：图1是待编辑底图、要修改什么（点名的对象/区域/属性）、未提及部分保持与底图一致；不要展开材质、光线、色彩、画质或大段保留清单，也不要逐条复述姿势/构图/服饰清单。风格转换类编辑必须把风格写成流畅陈述句，写出 2-3 个可观察特征（例如“呈现清晰的线稿轮廓、平涂色块与简洁的明暗分界”），不要只写风格名，也不要用冒号分点或“黑色线稿/硬边分界”这类生硬措辞，否则模型容易画成带白边的插画框。正向正文里不要写“不要XX/避免XX”之类否定句（例如不要白边/不要画框），否则会反向触发该元素，禁止项由系统 negative 字段处理。";

fn image_edit_refine_instruction(model: &str, has_visual_brief: bool) -> String {
    let model = model.trim().to_lowercase();
    let concise_qwen20 = model == "qwen-image-2.0"
        || (model.starts_with("qwen-image-2.0-") && !model.contains("pro"));
    let base = if has_visual_brief {
        IMAGE_EDIT_REFINE_INSTRUCTION_WITH_VISION
    } else {
        IMAGE_EDIT_REFINE_INSTRUCTION
    };
    if concise_qwen20 {
        format!("{base}\n{IMAGE_EDIT_REFINE_CONCISE_QWEN20}")
    } else {
        base.to_string()
    }
}

/// 本地扩散模型（ComfyUI SD/SDXL/SD3.5）的图生图优化约束：
/// 输出的是英文“目标画面”描述，而不是云端编辑模型需要的中文编辑指令/保留清单。
const IMAGE_EDIT_REFINE_INSTRUCTION_DIFFUSION: &str = "这是图生图/图片改写任务，目标模型是本地 ComfyUI / Stable Diffusion 扩散模型，只理解英文正向视觉提示词。用户编辑要求是最高优先级，但最终输出必须全部是英文：把用户的修改要求完整翻译并改写成修改后目标画面的英文视觉描述，不要输出任何中文字符。人物与人脸一致性仅次于用户要求：只要草稿/角色卡中已有主体人物的身份特征，必须把具体的英文身份锚点（明确年龄阶段如 child / teenager / young adult / middle-aged / elderly、发型/发色、标志性服装与配饰等可见特征）放在英文提示词最前面并保持不变；除用户明确要求改变年龄外，不得把人物画得更老或更年轻或跨年龄阶段；没有可见人物信息时不要凭空编造具体五官或年龄，只保留草稿已有的主体描述，避免换脸或年龄漂移。只写用户点名的修改内容及其目标状态：只改风格/媒介时只写明确英文风格名和 2–3 个可观察特征（媒介、笔触、材质、色彩、渲染方式），不要擅自新增用户未要求的场景、光线、色调、构图、流派或 quality 套话（例如只要求油画风格时不要写 portrait style、natural lighting、soft shadows、new scene 等）；换装/换背景/替换物体/角色写替换后的英文视觉属性与目标状态；移除物体时描述干净的目标画面，把禁止项交给系统英文 negative。你看不到底图，禁止猜测或编造底图中未提及的人物特征、服装、道具、场景、文字。不要写“图1/底图/编辑要求/保持底图一致/不裁切/不要/避免/negative prompt”等编辑元指令，也不要把“保留姿势/构图/其他不变”写成 same pose / same composition / keep unchanged 等英文词条——用户要求的保留由系统对本地图生图自动降低 denoise 来保持。最终英文提示词用逗号分隔简洁视觉短语，只包含目标风格/改动相关的词条，核心内容放最前面，控制在约 15–60 个英文单词（不超过 420 字符）。";
const IMAGE_EDIT_REFINE_INSTRUCTION_DIFFUSION_VISION: &str = "这是图生图/图片改写任务，目标模型是本地 ComfyUI / Stable Diffusion 扩散模型，只理解英文正向视觉提示词。用户编辑要求是最高优先级，但最终输出必须全部是英文：把用户的修改要求完整翻译并改写成修改后目标画面的英文视觉描述，不要输出任何中文字符。人物与人脸一致性仅次于用户要求：最终英文提示词最前面必须保留来自视觉简报的具体主体人物身份锚点（明确年龄阶段与年龄感如 child / teenager / young adult / middle-aged / elderly、脸型可见特征、发型/发色、肤色、标志性服装与配饰的英文描述），并确保与底图为同一人物且年龄阶段一致；除用户明确要求改变年龄外，不得把人物画得更老或更年轻或跨年龄阶段；只换风格/媒介时也要保留这段简短锚点防止换脸或年龄漂移，不要把简报里未提及的五官或外貌编成新特征。已附带视觉模型实际查看底图后的可见内容简报：只引用简报中与本次修改直接相关的主体类别、旧外观或环境衔接，准确写出用户点名的目标改动；只改风格/媒介时只写明确英文风格名和 2–3 个可观察特征，不要因为有了简报就新增用户未要求的场景、光线、色调、构图、流派或 quality 套话；换装/换背景/替换物体/角色写替换后的英文目标状态，不要把简报里旧对象的颜色/材质/背景属性带入新目标描述；移除物体时描述干净的目标画面，把禁止项交给系统英文 negative。禁止编造简报没有的人物特征、服装、道具、场景、文字，也不要把整张底图描述全部塞进提示词。不要写“图1/底图/编辑要求/保持底图一致/不裁切/不要/避免/negative prompt”等编辑元指令，也不要把“保留姿势/构图/其他不变”写成 same pose / same composition / keep unchanged 等英文词条——用户要求的保留由系统对本地图生图自动降低 denoise 来保持。最终英文提示词用逗号分隔简洁视觉短语，只包含目标风格/改动相关的词条，核心内容放最前面，控制在约 15–60 个英文单词（不超过 420 字符）。";
const IMAGE_EDIT_MASK_REFINE_INSTRUCTION_DIFFUSION: &str = "本次带局部遮罩：英文提示词只描述遮罩区域要生成的目标内容（例如需要修复或替换后的局部视觉状态），不要写“遮罩/mask/底图”等元指令；遮罩外由工作流保持底图不变。";

fn image_edit_refine_instruction_for(
    dialect: PromptDialect,
    model: &str,
    has_mask: bool,
    has_visual_brief: bool,
) -> String {
    if dialect == PromptDialect::DiffusionTags {
        let mut instruction = if has_visual_brief {
            IMAGE_EDIT_REFINE_INSTRUCTION_DIFFUSION_VISION.to_string()
        } else {
            IMAGE_EDIT_REFINE_INSTRUCTION_DIFFUSION.to_string()
        };
        if has_mask {
            instruction.push('\n');
            instruction.push_str(IMAGE_EDIT_MASK_REFINE_INSTRUCTION_DIFFUSION);
        }
        instruction
    } else {
        image_edit_refine_instruction(model, has_visual_brief)
    }
}

/// 本地扩散模型读不懂“保持姿势/构图/不裁切”这类文本约束；这些保留要求在
/// 图生图里主要靠去噪强度（denoise）控制。所有本地图生图在用户未显式传 denoise 时
/// 都使用保守去噪：只换风格 0.35，换装/换背景/增删物体 0.5；显式传 denoise 时
/// 以用户为准。带遮罩的局部重绘交给 inpaint 工作流，只在遮罩内修改、遮罩外保留原图。
fn local_diffusion_edit_denoise(user_request: &str) -> Option<f64> {
    // 先去掉“保留/保持/其他不变”这类保留要求，避免把“保留人物姿势和构图”
    // 误判成用户要修改姿势/人物；保留要求由较低 denoise 负责而不是去改主体。
    let change_text = user_request
        .split(['，', ',', '。', '.', '；', ';', '\n'])
        .map(str::trim)
        .filter(|clause| {
            !(clause.starts_with("保留")
                || clause.starts_with("保持")
                || clause.starts_with("不改变")
                || clause.starts_with("不要改变")
                || clause.starts_with("别改变")
                || clause.starts_with("别动")
                || clause.starts_with("其他不变")
                || clause.starts_with("其余不变")
                || clause.contains("保持不变")
                || clause.contains("保持原样")
                || clause.starts_with("keep ")
                || clause.starts_with("preserve "))
        })
        .collect::<Vec<_>>()
        .join(" ");
    let text = change_text.to_lowercase();
    let has_any = |words: &[&str]| words.iter().any(|word| text.contains(word));
    let style = has_any(&[
        "风格",
        "画风",
        "油画",
        "水彩",
        "动漫",
        "二次元",
        "漫画",
        "插画",
        "卡通",
        "素描",
        "线稿",
        "水墨",
        "国画",
        "像素",
        "赛博朋克",
        "蒸汽波",
        "胶片",
        "电影感",
        "复古",
        "写实",
        "厚涂",
        "手绘",
        "简笔画",
        "版画",
        "渲染",
        "动画",
        "吉卜力",
        "宫崎骏",
        "油画感",
        "水粉",
        "彩铅",
        "style",
        "painting",
        "watercolor",
        "anime",
        "sketch",
        "illustration",
        "cartoon",
        "film",
        "cinematic",
        "render",
        "3d",
    ]);
    let structural = has_any(&[
        "背景",
        "场景",
        "环境",
        "天空",
        "地面",
        "街道",
        "建筑",
        "室内",
        "户外",
        "换装",
        "服装",
        "衣服",
        "外套",
        "风衣",
        "羽绒服",
        "裙",
        "裤",
        "衬衫",
        "t恤",
        "鞋",
        "帽",
        "围巾",
        "配饰",
        "发型",
        "发色",
        "头发",
        "姿势",
        "动作",
        "转身",
        "回头",
        "抬手",
        "跑",
        "跳",
        "坐",
        "站",
        "蹲",
        "表情",
        "去掉",
        "移除",
        "删除",
        "清除",
        "拿掉",
        "水印",
        "文字",
        "添加",
        "增加",
        "加上",
        "加一个",
        "放一个",
        "换掉",
        "替换",
        "人物",
        "男孩",
        "女孩",
        "男人",
        "女人",
        "猫",
        "狗",
        "background",
        "scene",
        "outfit",
        "clothes",
        "jacket",
        "dress",
        "hair",
        "pose",
        "remove",
        "delete",
        "watermark",
        "text",
        "add",
        "replace",
    ]);
    if style && !structural {
        Some(0.35)
    } else {
        Some(0.5)
    }
}

fn prompt_target_for_route(job: &Job, route: &ModelRoute) -> PromptTarget {
    PromptTarget {
        kind: job.kind,
        provider: route.provider.clone(),
        model: route.model.clone(),
        workflow_ref: route
            .options
            .get("workflow_ref")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
    }
}

fn prompt_dialect_for_route(job: &Job, route: &ModelRoute) -> PromptDialect {
    select_prompt_skill(Some(&prompt_target_for_route(job, route)))
        .map(PromptSkill::prompt_dialect)
        .unwrap_or(PromptDialect::Natural)
}

/// 图生图常见漂移（尤其 qwen-image-2.0 换装时会把人物转身/重排构图）的负向守卫。
/// 按用户要求里点名的修改对象做排除，避免把用户想改的姿势/背景/服装也放进负向词。
fn image_edit_preserve_negative_terms(user_request: &str) -> Vec<&'static str> {
    let request = user_request.to_lowercase();
    let asks = |words: &[&str]| words.iter().any(|word| request.contains(word));
    let mut terms = vec!["无关新场景"];
    if !asks(&[
        "姿势", "动作", "回头", "转身", "坐下", "站起", "抬手", "跑", "跳", "拥抱", "行走", "低头",
        "抬头", "表情", "姿态",
    ]) {
        terms.push("改变人物姿势");
        terms.push("改变人物朝向");
    }
    if !asks(&[
        "构图", "机位", "角度", "景别", "镜头", "特写", "全景", "裁切", "取景", "视角",
    ]) {
        terms.push("改变构图");
        terms.push("改变主体位置");
    }
    if !asks(&[
        "背景", "场景", "环境", "户外", "室内", "雪山", "海边", "城市", "森林", "天空", "风景",
        "街道", "房间", "天台",
    ]) {
        terms.push("改变背景");
    }
    if !asks(&[
        "衣服",
        "服装",
        "外套",
        "风衣",
        "羽绒服",
        "裙",
        "裤",
        "衬衫",
        "t恤",
        "发色",
        "发型",
        "鞋",
        "帽",
        "围巾",
        "配饰",
        "换装",
        "穿搭",
    ]) {
        terms.push("改变服装");
    }
    if !asks(&[
        "去掉", "移除", "删除", "新增", "添加", "加上", "增加", "减少", "换掉", "拿掉",
    ]) {
        terms.push("新增或删除原有物体");
    }
    let asks_age_change = asks(&[
        "变老",
        "变年轻",
        "更年轻",
        "更老",
        "显老",
        "显年轻",
        "年轻一点",
        "年轻一些",
        "老一点",
        "老一些",
        "成熟一点",
        "成熟一些",
        "更成熟",
        "年龄改",
        "改年龄",
        "改变年龄",
        "调整年龄",
        "换年龄",
        "变成小孩",
        "变成儿童",
        "变成少年",
        "变成青年",
        "变成中年",
        "变成老人",
    ]);
    if !asks_age_change
        && !asks(&[
            "换人",
            "替换人物",
            "换脸",
            "换个脸",
            "人脸替换",
            "改成男人",
            "改成女人",
            "变成小孩",
            "变成老人",
            "变老",
            "变年轻",
            "改变年龄",
            "改年龄",
            "变成猫",
            "变成狗",
            "角色替换",
            "替换角色",
        ])
    {
        terms.push("改变人物身份");
        terms.push("改变人脸");
        terms.push("换脸");
        terms.push("五官变形");
        terms.push("人物不一致");
    }
    if !asks_age_change {
        terms.push("改变人物年龄");
        terms.push("人物变老");
        terms.push("人物变年轻");
    }
    if !asks(&[
        "边框",
        "画框",
        "相框",
        "白边",
        "留白",
        "漫画分格",
        "分镜",
        "拼贴",
        "海报",
    ]) {
        terms.push("白色边框");
        terms.push("装饰画框");
    }
    terms
}

/// 用户这次编辑是否明确要求改动人物脸部/身份/年龄/表情等。
/// 只有明确要求时才跳过本地编辑的人脸锁定；单纯写“保持脸部不变”等保留句不算改动要求。
fn image_edit_requests_face_change(user_request: &str) -> bool {
    let change_text = user_request
        .split(['，', ',', '。', '.', '；', ';', '\n'])
        .map(str::trim)
        .filter(|clause| {
            !(clause.starts_with("保留")
                || clause.starts_with("保持")
                || clause.starts_with("不改变")
                || clause.starts_with("不要改变")
                || clause.starts_with("别改变")
                || clause.starts_with("别动")
                || clause.starts_with("其他不变")
                || clause.starts_with("其余不变")
                || clause.contains("保持不变")
                || clause.contains("保持一致"))
        })
        .collect::<Vec<_>>()
        .join(" ");
    let lower = change_text.to_lowercase();
    const TERMS: &[&str] = &[
        "换脸",
        "换个脸",
        "人脸替换",
        "换人",
        "替换人物",
        "替换角色",
        "角色替换",
        "改变人物身份",
        "人物身份",
        "脸型",
        "五官",
        "容貌",
        "面容",
        "长相",
        "样貌",
        "面部",
        "脸部",
        "表情",
        "微笑",
        "笑容",
        "大笑",
        "哭",
        "皱眉",
        "张嘴",
        "闭嘴",
        "闭眼",
        "睁眼",
        "眨眼",
        "变老",
        "变年轻",
        "年轻一点",
        "年轻一些",
        "老一点",
        "老一些",
        "更年轻",
        "更老",
        "显老",
        "显年轻",
        "成熟一点",
        "成熟一些",
        "更成熟",
        "改变年龄",
        "改年龄",
        "调整年龄",
        "换年龄",
        "变成小孩",
        "变成儿童",
        "变成少年",
        "变成青年",
        "变成中年",
        "变成老人",
        "老人",
        "小孩",
        "儿童",
        "少年",
        "中年",
        "性别",
        "改成男人",
        "改成女人",
        "变男人",
        "变女人",
        "化妆",
        "卸妆",
        "胡子",
        "胡须",
        "皱纹",
        "雀斑",
        "伤疤",
        "美白",
        "肤色",
        "face swap",
        "identity",
        "facial",
        "expression",
        "smile",
        "frown",
        "age",
        "younger",
        "older",
        "gender",
        "makeup",
        "beard",
    ];
    if change_text.contains("脸")
        || change_text.contains("头发")
        || change_text.contains("发型")
        || change_text.contains("发色")
    {
        return true;
    }
    TERMS.iter().any(|term| lower.contains(term))
}

struct NoAssetSource;

impl AssetFileSource for NoAssetSource {
    fn read(&self, _id: sdw_domain::ids::AssetId) -> Result<AssetBytes, AppError> {
        Err(AppError::unavailable("未装配素材读取，无法解析首帧"))
    }
}

struct NoShotDetector;

impl ShotDetector for NoShotDetector {
    fn detect(&self, _bytes: &[u8], _extension: &str) -> Result<DetectedShots, String> {
        Err("未装配镜头切分（需要 ffmpeg）".into())
    }
}

struct NoFrameExtractor;

impl FrameExtractor for NoFrameExtractor {
    fn extract(&self, _bytes: &[u8], _extension: &str, _at_s: f64) -> Result<AssetBytes, String> {
        Err("未装配抽帧（需要 ffmpeg）".into())
    }
}

struct ImportedMediaCall {
    index: u64,
    asset: sdw_domain::asset::Asset,
    mime: String,
    usage: UsageStats,
    options: Value,
}

struct MediaBatchResult {
    calls: Vec<ImportedMediaCall>,
    usage: UsageStats,
    edited: bool,
    invocations: u64,
}

struct RouteAttemptError {
    error: ExecutorError,
    fallback: bool,
}

#[derive(Debug, Clone)]
struct InjectedRoutePrompt {
    prompt: String,
    negative: String,
    info: Value,
}

const MAX_VISUAL_REFINE_IMAGES: usize = 3;
const MAX_VISUAL_REFINE_IMAGE_BYTES: usize = 20 * 1024 * 1024;
const VISUAL_REFINE_BRIEF_OUTPUT_TOKENS: u64 = 700;
const MAX_VISUAL_REFINE_BRIEF_CHARS: usize = 3_000;

struct VisualRefineImage {
    asset_id: AssetId,
    label: String,
    role: String,
    description: String,
    bytes: Vec<u8>,
    mime: String,
}

struct VisualRefineResult {
    brief: Option<String>,
    info: Value,
}

impl VisualRefineResult {
    fn skipped(reason: impl Into<String>) -> Self {
        Self {
            brief: None,
            info: json!({
                "used": false,
                "reason": reason.into(),
            }),
        }
    }
}

impl RouteAttemptError {
    fn stop(error: ExecutorError) -> Self {
        Self {
            error,
            fallback: false,
        }
    }

    fn fallback(error: ExecutorError) -> Self {
        Self {
            error,
            fallback: true,
        }
    }
}

impl From<ExecutorError> for RouteAttemptError {
    fn from(error: ExecutorError) -> Self {
        Self::stop(error)
    }
}

pub struct ModelExecutor {
    routes: Arc<dyn ModelRouteResolver>,
    gateway: Arc<dyn ModelGateway>,
    assets: Arc<dyn GeneratedAssetSink>,
    costs: Arc<CostService>,
    refiner: PromptRefiner,
    projects: Option<Arc<dyn ProjectRepo>>,
    characters: Option<Arc<CharacterService>>,
    cards: Option<Arc<ResourceCardService>>,
    first_frames: Arc<dyn AssetFileSource>,
    shots: Arc<dyn ShotDetector>,
    frames: Arc<dyn FrameExtractor>,
    home: Option<PathBuf>,
}

impl ModelExecutor {
    pub fn new(
        routes: Arc<dyn ModelRouteResolver>,
        gateway: Arc<dyn ModelGateway>,
        assets: Arc<dyn GeneratedAssetSink>,
        costs: Arc<CostService>,
    ) -> Self {
        let refiner = PromptRefiner::new(routes.clone(), gateway.clone(), costs.clone());
        Self {
            routes,
            gateway,
            assets,
            costs,
            refiner,
            projects: None,
            characters: None,
            cards: None,
            first_frames: Arc::new(NoAssetSource),
            shots: Arc::new(NoShotDetector),
            frames: Arc::new(NoFrameExtractor),
            home: None,
        }
    }

    /// 装配工程创作设定、角色卡与风格卡，供图片/视频提示词自动引用。
    pub fn with_project_context(
        mut self,
        projects: Arc<dyn ProjectRepo>,
        characters: Arc<CharacterService>,
        cards: Arc<ResourceCardService>,
    ) -> Self {
        self.projects = Some(projects);
        self.characters = Some(characters);
        self.cards = Some(cards);
        self
    }

    /// 自动重绘卡片缩略图时，需要把真实生成结果同步成风格卡参考帧。
    pub fn with_home(mut self, home: PathBuf) -> Self {
        self.home = Some(home);
        self
    }

    /// 装配素材字节读取，用于把首帧图片转成 data URL 传给 provider。
    pub fn with_asset_source(mut self, source: Arc<dyn AssetFileSource>) -> Self {
        self.first_frames = source;
        self
    }

    /// 装配视频镜头切分/抽帧，用于逐镜头 VLM 分析。
    pub fn with_video_tools(
        mut self,
        shots: Arc<dyn ShotDetector>,
        frames: Arc<dyn FrameExtractor>,
    ) -> Self {
        self.shots = shots;
        self.frames = frames;
        self
    }

    /// 装配任务级提示词子会话。每个图片/视频任务会独立保存多轮改版上下文。
    pub fn with_prompt_sessions(mut self, sessions: Arc<dyn AgentRepo>) -> Self {
        self.refiner = self.refiner.clone().with_sessions(sessions);
        self
    }

    /// 装配 ask_user 挂起队列：提示词优化器判断用户意图确实不明确时可发起澄清提问，
    /// 与 Agent 共用同一个队列，桌面端/移动端/Web 都通过现有弹窗回答。
    pub fn with_prompt_user_asks(mut self, gate: Arc<dyn UserAskGate>) -> Self {
        self.refiner = self.refiner.clone().with_user_asks(gate);
        self
    }

    /// 带图优化：调用视觉模型描述底图/参考图中实际可见的内容，供文本优化器参考。
    ///
    /// 任何一步失败（未配置 models/vision、视觉模型不可用、成本确认取消、读图失败等）都
    /// 只记录在 `info` 里并降级回原来的纯文本提示词优化，不能让主作业因此失败。
    async fn build_visual_refine_brief(&self, job: &Job, user_request: &str) -> VisualRefineResult {
        let mut specs = match collect_job_references(
            job,
            self.projects.as_deref(),
            self.characters.as_deref(),
            MAX_VISUAL_REFINE_IMAGES,
        ) {
            Ok(specs) => specs,
            Err(error) => return VisualRefineResult::skipped(error.to_string()),
        };
        // 视频首尾帧不在多参考图列表里，但同样属于需要“看图”的输入。
        for (key, role, description) in [
            ("first_frame_asset_id", "first_frame", "首帧"),
            ("last_frame_asset_id", "last_frame", "末帧"),
        ] {
            if specs.len() >= MAX_VISUAL_REFINE_IMAGES {
                break;
            }
            let raw = input_string(&job.input, key);
            if raw.is_empty() {
                continue;
            }
            let Ok(asset_id) = raw.parse::<AssetId>() else {
                continue;
            };
            if specs.iter().any(|spec| spec.asset_id == asset_id) {
                continue;
            }
            specs.push(ReferenceSpec {
                asset_id,
                role: role.into(),
                label: description.into(),
                description: description.into(),
            });
        }
        if specs.is_empty() {
            return VisualRefineResult::skipped("作业没有可用于带图优化的底图或参考图");
        }

        let mut images = Vec::new();
        let mut skipped = Vec::new();
        for spec in specs {
            let file = match self.first_frames.read(spec.asset_id) {
                Ok(file) => file,
                Err(error) => {
                    skipped.push(format!("{}读取失败：{error}", spec.label));
                    continue;
                }
            };
            if !file.mime.starts_with("image/") {
                skipped.push(format!("{}不是图片（{}）", spec.label, file.mime));
                continue;
            }
            if file.bytes.len() > MAX_VISUAL_REFINE_IMAGE_BYTES {
                skipped.push(format!("{}超过 20MB", spec.label));
                continue;
            }
            images.push(VisualRefineImage {
                asset_id: spec.asset_id,
                label: spec.label,
                role: spec.role,
                description: spec.description,
                bytes: file.bytes,
                mime: file.mime,
            });
        }
        let mut base_info = Map::new();
        if !skipped.is_empty() {
            base_info.insert("skipped".into(), json!(skipped));
        }
        if images.is_empty() {
            let mut info = base_info;
            info.insert("used".into(), json!(false));
            info.insert("reason".into(), json!("没有可读取的图片素材用于带图优化"));
            return VisualRefineResult {
                brief: None,
                info: Value::Object(info),
            };
        }

        let routes = match self.routes.resolve_candidates_for(
            job.project_id,
            &ModelRouteRequirement::for_kind(JobKind::Vision),
        ) {
            Ok(routes) if !routes.is_empty() => routes,
            Ok(_) => {
                let mut info = base_info;
                info.insert("used".into(), json!(false));
                info.insert(
                    "reason".into(),
                    json!("未配置 models/vision，无法生成参考图视觉简报"),
                );
                return VisualRefineResult {
                    brief: None,
                    info: Value::Object(info),
                };
            }
            Err(error) => {
                let mut info = base_info;
                info.insert("used".into(), json!(false));
                info.insert(
                    "reason".into(),
                    json!(format!("解析视觉模型路由失败：{error}")),
                );
                return VisualRefineResult {
                    brief: None,
                    info: Value::Object(info),
                };
            }
        };

        let subject = format!("job:{}", job.id);
        let mut pending: Vec<usize> = (0..images.len()).collect();
        let mut successes: Vec<(usize, String, String)> = Vec::new();
        let mut failures = Vec::new();
        let mut usage = UsageStats::default();
        for route in &routes {
            if pending.is_empty() {
                break;
            }
            let cost_input = crate::ports::MediaCostInput {
                count: pending.len() as u64,
                ..image_cost_input()
            };
            let summary = format!("带图提示词优化：{} 张底图/参考图视觉简报", pending.len());
            let tickets = match self
                .costs
                .authorize_media_invocations(
                    route,
                    cost_input,
                    summary,
                    &subject,
                    Some(job.project_id),
                )
                .await
            {
                Ok(tickets) => tickets,
                Err(error) => {
                    failures.push(format!("{}: {error}", route.model));
                    continue;
                }
            };
            if tickets.len() != pending.len() {
                for ticket in &tickets {
                    self.costs.release(ticket);
                }
                failures.push(format!(
                    "{}: 视觉简报预算凭据数量不匹配（需要 {}，实际 {}）",
                    route.model,
                    pending.len(),
                    tickets.len()
                ));
                continue;
            }
            let mut next_pending = Vec::new();
            for (slot, &image_index) in pending.iter().enumerate() {
                let image = &images[image_index];
                let request = crate::ports::VisionRequest {
                    bytes: image.bytes.clone(),
                    mime: image.mime.clone(),
                    prompt: build_visual_brief_prompt(image, user_request),
                    max_tokens: VISUAL_REFINE_BRIEF_OUTPUT_TOKENS,
                };
                match self.gateway.vision(route, &request).await {
                    Ok(result) => {
                        let text = clean_visual_brief_text(&result.text);
                        if text.is_empty() {
                            self.costs.release(&tickets[slot]);
                            failures.push(format!("{}: {} 返回空简报", route.model, image.label));
                            next_pending.push(image_index);
                            continue;
                        }
                        if let Err(error) = self.costs.settle(&tickets[slot], result.usage) {
                            self.costs.release(&tickets[slot]);
                            failures.push(format!("{}: 回写视觉用量失败：{error}", route.model));
                            next_pending.push(image_index);
                            continue;
                        }
                        merge_usage(&mut usage, result.usage);
                        successes.push((image_index, route.model.clone(), text));
                    }
                    Err(error) => {
                        self.costs.release(&tickets[slot]);
                        failures.push(format!(
                            "{}: {} 视觉简报失败：{error}",
                            route.model, image.label
                        ));
                        next_pending.push(image_index);
                    }
                }
            }
            pending = next_pending;
        }

        if successes.is_empty() {
            let mut info = base_info;
            info.insert("used".into(), json!(false));
            info.insert(
                "reason".into(),
                json!(if failures.is_empty() {
                    "视觉模型未返回可用简报".to_string()
                } else {
                    failures.join("；")
                }),
            );
            return VisualRefineResult {
                brief: None,
                info: Value::Object(info),
            };
        }

        successes.sort_by_key(|(index, _, _)| *index);
        let mut sections = Vec::new();
        let mut image_infos = Vec::new();
        let mut model_used: Option<String> = None;
        for (index, model, text) in successes {
            let image = &images[index];
            if model_used.is_none() {
                model_used = Some(model.clone());
            }
            sections.push(format!(
                "{}（{}/{}）：{}",
                image.label, image.role, image.description, text
            ));
            image_infos.push(json!({
                "asset_id": image.asset_id.to_string(),
                "label": image.label,
                "role": image.role,
                "description": image.description,
                "model": model,
                "brief": text,
            }));
        }
        let combined = sections.join("\n");
        let mut info = base_info;
        info.insert("used".into(), json!(true));
        info.insert("model".into(), json!(model_used));
        info.insert("text".into(), json!(combined));
        info.insert("images".into(), Value::Array(image_infos));
        info.insert("prompt_tokens".into(), json!(usage.prompt_tokens));
        info.insert("completion_tokens".into(), json!(usage.completion_tokens));
        if !failures.is_empty() {
            info.insert("warnings".into(), json!(failures));
        }
        VisualRefineResult {
            brief: Some(combined),
            info: Value::Object(info),
        }
    }

    /// 视频逐镜头 VLM：切镜头 → 取每镜中点帧 → 逐帧描述。
    async fn run_shot_analysis(
        &self,
        job: &Job,
        route: &crate::ports::ModelRoute,
        file: &AssetBytes,
        prompt: &str,
        subject: &str,
    ) -> Result<Value, ExecutorError> {
        const MAX_VIDEO_BYTES: usize = 1024 * 1024 * 1024;
        if !file.mime.starts_with("video/") {
            return Err(ExecutorError::Failed(format!(
                "逐镜头分析需要视频素材（当前 {}）",
                file.mime
            )));
        }
        if file.bytes.len() > MAX_VIDEO_BYTES {
            return Err(ExecutorError::Failed("视频素材不能超过 1GB".into()));
        }
        let extension = video_extension_for(&file.mime);
        let detected = self
            .shots
            .detect_with_motion(&file.bytes, extension)
            .map_err(ExecutorError::Failed)?;
        if detected.shots.duration_s <= 0.0 || detected.shots.shots.is_empty() {
            return Err(ExecutorError::Failed("没有检测到有效镜头".into()));
        }
        let max_frames = job
            .input
            .get("max_shots")
            .and_then(Value::as_u64)
            .map(|value| value as usize)
            .unwrap_or(DEFAULT_SHOT_FRAMES)
            .clamp(1, MAX_SHOT_FRAMES);
        let picked_indices = pick_shot_indices(detected.shots.shots.len(), max_frames);
        let picked = picked_indices
            .iter()
            .map(|index| detected.shots.shots[*index])
            .collect::<Vec<_>>();
        let picked_evidence = picked_indices
            .iter()
            .map(|index| detected.motion_evidence.get(*index).cloned())
            .collect::<Vec<_>>();
        let motion_failed = detected.motion_error.is_some();
        let motion_error = detected.motion_error.clone();

        let midpoints: Vec<f64> = picked
            .iter()
            .map(|(start_s, end_s)| (start_s + end_s) / 2.0)
            .collect();
        let extracted = self
            .frames
            .extract_many(&file.bytes, extension, &midpoints)
            .map_err(ExecutorError::Failed)?;
        if extracted.len() != picked.len() {
            return Err(ExecutorError::Failed(format!(
                "抽帧数量不匹配：需要 {}，实际 {}",
                picked.len(),
                extracted.len()
            )));
        }

        let shot_count = picked.len();
        let calls = picked
            .iter()
            .copied()
            .zip(picked_evidence)
            .zip(extracted)
            .enumerate()
            .map(|(index, (((start_s, end_s), evidence), frame))| {
                let route = route.clone();
                let costs = self.costs.clone();
                let gateway = self.gateway.clone();
                let prompt = shot_vision_prompt(prompt, evidence.as_ref(), motion_failed);
                let subject = subject.to_string();
                let project_id = job.project_id;
                async move {
                    let ticket = costs
                        .authorize_media(
                            &route,
                            image_cost_input(),
                            format!(
                                "视频镜头分析：第 {}/{} 个镜头 {:.1}s–{:.1}s",
                                index + 1,
                                shot_count,
                                start_s,
                                end_s
                            ),
                            subject,
                            Some(project_id),
                        )
                        .await
                        .map_err(cost_error)?;
                    let result = match gateway
                        .vision(
                            &route,
                            &crate::ports::VisionRequest {
                                bytes: frame.bytes,
                                mime: frame.mime,
                                prompt,
                                max_tokens: MAX_JOB_OUTPUT_TOKENS,
                            },
                        )
                        .await
                    {
                        Ok(result) => result,
                        Err(error) => {
                            costs.release(&ticket);
                            return Err(to_executor_error(error));
                        }
                    };
                    costs.settle(&ticket, result.usage).map_err(cost_error)?;
                    Ok((
                        json!({
                            "index": index,
                            "start_s": start_s,
                            "end_s": end_s,
                            "evidence": evidence.as_ref().map(shot_evidence_value),
                            "text": result.text
                        }),
                        result.usage,
                    ))
                }
            });

        let mut shot_outputs = Vec::with_capacity(shot_count);
        let mut total_usage = UsageStats::default();
        for result in join_all(calls).await {
            let (output, usage) = result?;
            merge_usage(&mut total_usage, usage);
            shot_outputs.push(output);
        }
        Ok(json!({
            "shots": shot_outputs,
            "shot_count": shot_outputs.len(),
            "duration_s": detected.shots.duration_s,
            "model": route.model,
            "motion_evidence_error": motion_error,
            "usage": usage_json(total_usage)
        }))
    }

    /// 审阅自动检查：图片单次调用，视频按 0.2 秒抽帧并在一次预算确认内逐帧检查。
    async fn run_review_auto_check(&self, job: &Job) -> Result<Value, ExecutorError> {
        let requirement = ModelRouteRequirement::for_kind(JobKind::Vision);
        let routes = self
            .routes
            .resolve_candidates_for(job.project_id, &requirement)
            .map_err(ExecutorError::Unavailable)?;
        let routes = prioritize_job_routes(routes, &job.input);
        if routes.is_empty() {
            return Err(ExecutorError::Unavailable(
                "未配置 models/vision，请先在配置页启用视觉模型".into(),
            ));
        }
        let asset_id = parse_asset_id(&job.input)
            .ok_or_else(|| ExecutorError::Failed("自动检查缺少合法 asset_id".into()))?;
        let file =
            Arc::new(self.first_frames.read(asset_id).map_err(|error| {
                ExecutorError::Failed(format!("读取自动检查素材失败: {error}"))
            })?);
        let prompt = job
            .input
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(REVIEW_CHECK_PROMPT);
        let primary_model = routes[0].model.clone();
        let mut last_error = None;
        for (index, route) in routes.iter().enumerate() {
            match self
                .run_review_check_on_route(job, route, &file, prompt, REVIEW_SAMPLE_INTERVAL_SECS)
                .await
            {
                Ok(mut value) => {
                    if index > 0 {
                        if let Some(object) = value.as_object_mut() {
                            object.insert("fallback_from".into(), json!(primary_model));
                            object.insert("fallback_used".into(), json!(route.model));
                            object.insert("fallback_index".into(), json!(index));
                        }
                    }
                    return Ok(value);
                }
                Err(attempt) if attempt.fallback && index + 1 < routes.len() => {
                    last_error = Some(attempt.error);
                }
                Err(attempt) => return Err(attempt.error),
            }
        }
        Err(last_error
            .unwrap_or_else(|| ExecutorError::Unavailable("没有可用的视觉模型路由".into())))
    }

    async fn run_review_check_on_route(
        &self,
        job: &Job,
        route: &ModelRoute,
        file: &Arc<AssetBytes>,
        prompt: &str,
        interval_s: f64,
    ) -> Result<Value, RouteAttemptError> {
        let is_image = file.mime.starts_with("image/");
        let is_video = file.mime.starts_with("video/");
        if !is_image && !is_video {
            return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                "自动检查仅支持图片或视频（当前 {}）",
                file.mime
            ))));
        }
        if is_image && file.bytes.len() > 20 * 1024 * 1024 {
            return Err(RouteAttemptError::stop(ExecutorError::Failed(
                "自动检查图片不能超过 20MB".into(),
            )));
        }
        if is_video && file.bytes.len() > 1024 * 1024 * 1024 {
            return Err(RouteAttemptError::stop(ExecutorError::Failed(
                "自动检查视频不能超过 1GB".into(),
            )));
        }

        let (extension, sample_times, calls) = if is_video {
            let extension = video_extension_for(&file.mime);
            let detected = self.shots.detect(&file.bytes, extension).map_err(|error| {
                RouteAttemptError::stop(ExecutorError::Failed(format!(
                    "视频时长/镜头检测失败: {error}"
                )))
            })?;
            if !detected.duration_s.is_finite() || detected.duration_s <= 0.0 {
                return Err(RouteAttemptError::stop(ExecutorError::Failed(
                    "视频时长无效，无法自动检查".into(),
                )));
            }
            let frame_count = (detected.duration_s / interval_s).ceil() as usize;
            let mut times: Vec<f64> = (0..frame_count.max(1))
                .map(|index| index as f64 * interval_s)
                .take_while(|time| *time < detected.duration_s)
                .collect();
            if times.is_empty() {
                times.push(0.0);
            }
            let calls = times.len();
            (extension.to_string(), times, calls)
        } else {
            (String::new(), Vec::new(), 1)
        };

        let cost_input = MediaCostInput {
            count: calls as u64,
            ..image_cost_input()
        };
        let summary = if is_video {
            format!(
                "审阅自动检查：视频按 {:.1} 秒抽帧，共 {} 帧",
                interval_s, calls
            )
        } else {
            "审阅自动检查：图片 1 张".to_string()
        };
        let subject = format!("job:{}", job.id);
        let tickets = self
            .costs
            .authorize_media_invocations(route, cost_input, summary, &subject, Some(job.project_id))
            .await
            .map_err(|error| RouteAttemptError::stop(cost_error(error)))?;
        if tickets.len() != calls {
            for ticket in &tickets {
                self.costs.release(ticket);
            }
            return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                "自动检查预算凭据数量不匹配：需要 {calls}，实际 {}",
                tickets.len()
            ))));
        }

        let mut results = Vec::with_capacity(calls);
        let mut total_usage = UsageStats::default();
        if is_image {
            let response = match self
                .gateway
                .vision(
                    route,
                    &crate::ports::VisionRequest {
                        bytes: file.bytes.clone(),
                        mime: file.mime.clone(),
                        prompt: prompt.to_string(),
                        max_tokens: MAX_JOB_OUTPUT_TOKENS,
                    },
                )
                .await
            {
                Ok(result) => result,
                Err(error) => {
                    self.costs.release(&tickets[0]);
                    return Err(RouteAttemptError::fallback(to_executor_error(error)));
                }
            };
            if response.text.trim().is_empty() {
                self.costs.release(&tickets[0]);
                return Err(RouteAttemptError::fallback(ExecutorError::Failed(
                    "视觉模型返回了空结果".into(),
                )));
            }
            self.costs
                .settle(&tickets[0], response.usage)
                .map_err(|error| RouteAttemptError::stop(cost_error(error)))?;
            merge_usage(&mut total_usage, response.usage);
            results.push(parse_review_frame(None, &response.text)?);
        } else {
            let extractor = self.frames.clone();
            let video = Arc::clone(file);
            let extension = extension.clone();
            let (sender, mut receiver) =
                tokio::sync::mpsc::channel::<Result<(f64, AssetBytes), String>>(2);
            let extraction = tokio::task::spawn_blocking(move || {
                let result = extractor.extract_many_with(
                    &video.bytes,
                    &extension,
                    &sample_times,
                    &mut |at_s, frame| {
                        sender
                            .blocking_send(Ok((at_s, frame)))
                            .map_err(|_| "自动检查已停止".to_string())
                    },
                );
                if let Err(error) = &result {
                    let _ = sender.blocking_send(Err(error.clone()));
                }
                result
            });

            let processing: Result<(), RouteAttemptError> = async {
                for index in 0..calls {
                    let (time_s, frame) = match receiver.recv().await {
                        Some(Ok(frame)) => frame,
                        Some(Err(error)) => {
                            for ticket in &tickets[index..] {
                                self.costs.release(ticket);
                            }
                            return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                                "视频按 {:.1} 秒抽帧失败: {error}",
                                interval_s
                            ))));
                        }
                        None => {
                            for ticket in &tickets[index..] {
                                self.costs.release(ticket);
                            }
                            return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                                "抽帧数量不匹配：需要 {calls}，实际只收到 {index}"
                            ))));
                        }
                    };
                    let frame_prompt = format!(
                        "{prompt}\n\n当前是视频第 {}/{} 帧，时间点 {:.1}s（每 {:.1}s 采样）。请只检查这一帧。",
                        index + 1,
                        calls,
                        time_s,
                        interval_s
                    );
                    let response = match self
                        .gateway
                        .vision(
                            route,
                            &crate::ports::VisionRequest {
                                bytes: frame.bytes,
                                mime: frame.mime,
                                prompt: frame_prompt,
                                max_tokens: MAX_JOB_OUTPUT_TOKENS,
                            },
                        )
                        .await
                    {
                        Ok(result) => result,
                        Err(error) => {
                            for ticket in &tickets[index..] {
                                self.costs.release(ticket);
                            }
                            let converted = to_executor_error(error);
                            return Err(if index == 0 {
                                RouteAttemptError::fallback(converted)
                            } else {
                                RouteAttemptError::stop(converted)
                            });
                        }
                    };
                    if response.text.trim().is_empty() {
                        for ticket in &tickets[index..] {
                            self.costs.release(ticket);
                        }
                        let error = ExecutorError::Failed(format!(
                            "视觉模型对第 {} 帧返回了空结果",
                            index + 1
                        ));
                        return Err(if index == 0 {
                            RouteAttemptError::fallback(error)
                        } else {
                            RouteAttemptError::stop(error)
                        });
                    }
                    if let Err(error) = self.costs.settle(&tickets[index], response.usage) {
                        for ticket in &tickets[index..] {
                            self.costs.release(ticket);
                        }
                        return Err(RouteAttemptError::stop(cost_error(error)));
                    }
                    merge_usage(&mut total_usage, response.usage);
                    results.push(parse_review_frame(Some(time_s), &response.text)?);
                }
                Ok(())
            }
            .await;

            drop(receiver);
            let extraction = extraction.await;
            processing?;
            match extraction {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                        "视频按 {:.1} 秒抽帧失败: {error}",
                        interval_s
                    ))));
                }
                Err(error) => {
                    return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                        "视频抽帧线程失败: {error}"
                    ))));
                }
            }
        }

        let needs_attention = results
            .iter()
            .any(|result| result["verdict"].as_str() == Some("needs_attention"));
        let issues: Vec<Value> = results
            .iter()
            .filter_map(|result| result.get("issues").and_then(Value::as_array))
            .flatten()
            .cloned()
            .collect();
        let summary = if needs_attention {
            let details: Vec<String> = results
                .iter()
                .filter(|result| result["verdict"].as_str() == Some("needs_attention"))
                .filter_map(|result| result["summary"].as_str())
                .filter(|value| !value.trim().is_empty())
                .take(3)
                .map(str::to_string)
                .collect();
            if details.is_empty() {
                "自动检查发现需要人工关注的内容".to_string()
            } else {
                format!("发现需要关注的内容：{}", details.join("；"))
            }
        } else if is_video {
            format!(
                "已按 {:.1} 秒间隔检查 {} 帧，未发现明显问题",
                interval_s, calls
            )
        } else {
            results
                .first()
                .and_then(|result| result["summary"].as_str())
                .filter(|value| !value.trim().is_empty())
                .unwrap_or("未发现明显问题")
                .to_string()
        };
        Ok(json!({
            "status": if needs_attention { "needs_attention" } else { "passed" },
            "summary": short_review_text(&summary, 400),
            "issues": issues,
            "frames_checked": calls,
            "sample_interval_s": if is_video { Some(interval_s) } else { None },
            "frames": results,
            "model": route.model,
            "usage": usage_json(total_usage)
        }))
    }
}

#[async_trait]
impl JobExecutor for ModelExecutor {
    async fn execute(&self, job: &Job) -> Result<Value, ExecutorError> {
        if is_auto_check_job(job) {
            return self.run_review_auto_check(job).await;
        }
        if !matches!(
            job.kind,
            JobKind::Text
                | JobKind::Image
                | JobKind::Video
                | JobKind::Audio
                | JobKind::Asr
                | JobKind::Vision
        ) {
            return Err(ExecutorError::Unavailable(format!(
                "暂未接入 {} 作业执行器",
                kind_key(job.kind)
            )));
        }

        let requirement =
            model_requirement_for_job(job, self.projects.as_deref(), self.cards.as_deref())?;
        let routes = self
            .routes
            .resolve_candidates_for(job.project_id, &requirement)
            .map_err(ExecutorError::Unavailable)?;
        let routes = prioritize_job_routes(routes, &job.input);
        if routes.is_empty() {
            return Err(ExecutorError::Unavailable(format!(
                "未配置 models/{}，请先在配置页启用模型",
                kind_key(job.kind)
            )));
        }
        let has_edit_base = has_image_edit_base(job);
        let primary_target = routes
            .first()
            .map(|route| prompt_target_for_route(job, route));
        let primary_dialect = routes
            .first()
            .map(|route| prompt_dialect_for_route(job, route))
            .unwrap_or(PromptDialect::Natural);
        let diffusion_dialect = primary_dialect == PromptDialect::DiffusionTags;
        let mut effective_job = job.clone();
        let reference_limit = routes
            .first()
            .map(|route| max_reference_images(route, job.kind))
            .unwrap_or(0);
        let (mut prompt, mut compiled_negative) = if job.kind == JobKind::Asr {
            (
                job.input
                    .get("prompt")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
                String::new(),
            )
        } else if matches!(job.kind, JobKind::Image | JobKind::Video) {
            prompt_from_project_job(
                job,
                self.projects.as_deref(),
                self.characters.as_deref(),
                self.cards.as_deref(),
                reference_limit,
                primary_dialect,
            )
            .await?
        } else {
            (prompt_from_input(&job.input)?, String::new())
        };
        if has_edit_base && !diffusion_dialect && !prompt.contains("保持与底图一致") {
            prompt = append_clause(&prompt, IMAGE_EDIT_INSTRUCTION);
        }
        let user_request_text = if matches!(job.kind, JobKind::Image | JobKind::Video) {
            media_user_request(job)
        } else {
            String::new()
        };
        let mut refine_info = None;
        if matches!(job.kind, JobKind::Image | JobKind::Video) && wants_ai_refine(job) {
            let requested_rounds = job
                .input
                .get("ai_refine_rounds")
                .or_else(|| job.input.get("refine_rounds"))
                .and_then(Value::as_u64)
                .map(|value| value as u32)
                .unwrap_or(DEFAULT_PROMPT_REFINE_ROUNDS)
                .min(MAX_PROMPT_REFINE_ROUNDS);
            let rounds = requested_rounds;
            if rounds > 0 {
                // 图生图优化时不把工程设定/logline 喂给文本模型，避免它编造与底图无关的场景；
                // 底图/参考图的可观察内容改由视觉模型生成简报，失败时自动退回纯文本优化。
                let context = if has_edit_base {
                    None
                } else {
                    project_creative_for_job(job, self.projects.as_deref())?
                        .map(|creative| project_context_for_refine(&creative))
                };
                let target = primary_target.clone();
                let has_mask = has_non_empty_str(&job.input, "mask_asset_id");
                let has_text_route = self
                    .routes
                    .resolve_candidates_for(
                        job.project_id,
                        &ModelRouteRequirement::for_kind(JobKind::Text),
                    )
                    .map(|routes| !routes.is_empty())
                    .unwrap_or(false);
                let visual = if has_text_route {
                    self.build_visual_refine_brief(job, &user_request_text)
                        .await
                } else {
                    VisualRefineResult::skipped("未配置 models/text，跳过带图优化")
                };
                let visual_info = visual.info.clone();
                let visual_brief_text = visual.brief;
                let edit_refine_instruction = has_edit_base.then(|| {
                    image_edit_refine_instruction_for(
                        primary_dialect,
                        routes
                            .first()
                            .map(|route| route.model.as_str())
                            .unwrap_or(""),
                        has_mask,
                        visual_brief_text.is_some(),
                    )
                });
                let session_id = prompt_session_id(job, true);
                let revision = job
                    .input
                    .get("revision_request")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|text| !text.is_empty());
                let outcome = self
                    .refiner
                    .optimize_media_prompt_with_visual_brief(
                        job.project_id,
                        &user_request_text,
                        &prompt,
                        context.as_deref(),
                        rounds,
                        &format!("job:{}", job.id),
                        target,
                        session_id,
                        revision,
                        edit_refine_instruction.as_deref(),
                        visual_brief_text.as_deref(),
                    )
                    .await;
                match outcome {
                    Ok(outcome) => {
                        prompt = outcome.prompt;
                        let profile = select_model_prompt_profile(primary_target.as_ref());
                        let raw_parameters = outcome.parameters.clone();
                        let applied_ai_parameters =
                            validate_profile_parameters(profile, &raw_parameters);
                        // AI 按模型 profile 推荐的细节参数只填充用户没有显式设置的键；
                        // 用户手填/界面选的参数永远优先，不能被执行器反过来覆盖。
                        if let Some(input) = effective_job.input.as_object_mut() {
                            for (key, value) in &applied_ai_parameters {
                                input.entry(key.clone()).or_insert_with(|| value.clone());
                            }
                        }
                        refine_info = Some(json!({
                            "rounds": outcome.rounds.len(),
                            "model": outcome.model,
                            "prompt_tokens": outcome.usage.prompt_tokens,
                            "completion_tokens": outcome.usage.completion_tokens,
                            "skill_id": outcome.skill_id,
                            "skill_title": outcome.skill_title,
                            "skill_source_kind": outcome.skill_source_kind,
                            "skill_source_url": outcome.skill_source_url,
                            "profile_id": profile.map(|item| item.id.as_str()),
                            "profile_title": profile.map(|item| item.title.as_str()),
                            "parameters": raw_parameters,
                            "applied_parameters": Value::Object(applied_ai_parameters.clone()),
                            "dialect": primary_dialect.as_str(),
                            "visual_brief": visual_info,
                            "intent": outcome.intent.as_ref().map(|intent| json!({
                                "summary": intent.summary,
                                "focus_points": intent.focus_points,
                            })),
                            "clarifications": outcome.clarifications,
                            "session_id": outcome.session_id,
                            "prompt_chars": prompt.chars().count(),
                            "steps": outcome.rounds.iter().map(|round| json!({
                                "round": round.round,
                                "focus": round.focus,
                                "output": round.output,
                            })).collect::<Vec<_>>(),
                        }));
                    }
                    Err(error) => {
                        refine_info = Some(json!({
                            "skipped": true,
                            "reason": error.to_string(),
                            "prompt_chars": prompt.chars().count(),
                            "visual_brief": visual_info,
                        }));
                    }
                }
            }
        }
        if has_edit_base && !diffusion_dialect {
            let preserves_reference = [
                "与底图一致",
                "保持底图",
                "保持原样",
                "保持不变",
                "保持一致",
                "与图1一致",
                "与图 1 一致",
                "沿用底图",
                "沿用图1",
                "沿用图 1",
            ]
            .iter()
            .any(|phrase| prompt.contains(phrase));
            if !preserves_reference {
                prompt = append_clause(&prompt, IMAGE_EDIT_INSTRUCTION);
            }
            if has_non_empty_str(&job.input, "mask_asset_id")
                && !prompt.contains("遮罩外保持底图不变")
            {
                prompt = append_clause(&prompt, IMAGE_EDIT_MASK_INSTRUCTION);
            }
            if !user_request_text.trim().is_empty() {
                let terms = image_edit_preserve_negative_terms(&user_request_text);
                compiled_negative = merge_negative_terms(&compiled_negative, &terms);
            }
        }
        // 用户在自然语言里写的“不要文字/禁止水印”等明确禁止项也要进入 negative 通道，
        // 不能被优化器丢掉，也不能留在正向里反向触发。本地扩散模型只理解英文 negative，
        // 中文禁止项不直接塞进 CLIP（通用英文文字守卫会覆盖文字/水印等常见项）。
        if matches!(job.kind, JobKind::Image | JobKind::Video) && !user_request_text.is_empty() {
            let mut raw_negatives = extract_prompt_negative_terms(&user_request_text);
            if diffusion_dialect {
                raw_negatives.retain(|term| !prompt_contains_cjk(term));
            }
            if !raw_negatives.is_empty() {
                let refs: Vec<&str> = raw_negatives.iter().map(String::as_str).collect();
                compiled_negative = merge_negative_terms(&compiled_negative, &refs);
            }
        }
        // 风格实测里文字/伪文字/水印是最常见的污染；用户没有要求画内文字时，
        // 自动把通用视觉文字守卫并入 negative，再由具体模型 skill 决定走独立字段还是内联。
        let visual_text_guard =
            matches!(job.kind, JobKind::Image | JobKind::Video) && !job_requests_visible_text(job);
        if visual_text_guard {
            let guard_zh = !diffusion_dialect && prompt_contains_cjk(&prompt);
            compiled_negative =
                merge_negative_terms(&compiled_negative, visual_text_guard_terms(guard_zh));
        }
        let subject = format!("job:{}", job.id);
        let summary = if job.kind == JobKind::Asr {
            "语音转写作业".to_string()
        } else {
            format!("{} 作业：{}", kind_key(job.kind), short_prompt(&prompt))
        };
        let primary_model = routes[0].model.clone();
        let mut last_error = None;
        for (index, route) in routes.iter().enumerate() {
            let route_prompt = if matches!(job.kind, JobKind::Image | JobKind::Video) {
                inject_route_prompt(
                    &effective_job,
                    route,
                    &prompt,
                    &compiled_negative,
                    visual_text_guard,
                )
            } else {
                InjectedRoutePrompt {
                    prompt: prompt.clone(),
                    negative: String::new(),
                    info: Value::Null,
                }
            };
            match self
                .execute_on_route(
                    &effective_job,
                    route,
                    &route_prompt,
                    refine_info.clone(),
                    &subject,
                    &summary,
                )
                .await
            {
                Ok(mut value) => {
                    if index > 0 {
                        if let Some(object) = value.as_object_mut() {
                            object.insert("fallback_from".into(), json!(primary_model.clone()));
                            object.insert("fallback_used".into(), json!(route.model.clone()));
                            object.insert("fallback_index".into(), json!(index));
                            if let Some(execution) =
                                object.get_mut("execution").and_then(Value::as_object_mut)
                            {
                                execution
                                    .insert("fallback_from".into(), json!(primary_model.clone()));
                                execution
                                    .insert("fallback_used".into(), json!(route.model.clone()));
                                execution.insert("fallback_index".into(), json!(index));
                            }
                        }
                    }
                    return Ok(value);
                }
                Err(attempt) if attempt.fallback && index + 1 < routes.len() => {
                    last_error = Some(attempt.error);
                }
                Err(attempt) => return Err(attempt.error),
            }
        }
        Err(last_error.unwrap_or_else(|| ExecutorError::Unavailable("没有可用的模型路由".into())))
    }
}

impl ModelExecutor {
    #[allow(clippy::too_many_arguments)]
    async fn execute_on_route(
        &self,
        job: &Job,
        route: &ModelRoute,
        injected: &InjectedRoutePrompt,
        refine_info: Option<Value>,
        subject: &str,
        summary: &str,
    ) -> Result<Value, RouteAttemptError> {
        let prompt = injected.prompt.as_str();
        let compiled_negative = injected.negative.as_str();
        match job.kind {
            JobKind::Text => {
                if job.input.get("format").and_then(Value::as_str) == Some("blockout") {
                    return self
                        .run_blockout_plan(job, route, prompt, subject)
                        .await
                        .map_err(RouteAttemptError::stop);
                }
                let ticket = self
                    .costs
                    .authorize_text(
                        route,
                        summary,
                        prompt.chars().count(),
                        MAX_JOB_OUTPUT_TOKENS,
                        subject,
                        Some(job.project_id),
                    )
                    .await
                    .map_err(cost_error)?;
                let (text, usage) = match self
                    .gateway
                    .chat_with_usage(route, prompt, MAX_JOB_OUTPUT_TOKENS)
                    .await
                {
                    Ok(value) => value,
                    Err(error) => {
                        self.costs.release(&ticket);
                        return Err(RouteAttemptError::fallback(to_executor_error(error)));
                    }
                };
                self.costs.settle(&ticket, usage).map_err(cost_error)?;
                Ok(json!({
                    "text": text,
                    "model": route.model.clone(),
                    "usage": usage_json(usage)
                }))
            }
            JobKind::Image | JobKind::Video | JobKind::Audio => {
                let mut media_input = media_input(&job.input, job.kind);
                let mut options = self.media_options(job, route)?;
                // 默认关闭供应商的提示词改写：提示词优化已由本地文本模型按用户要求完成，
                // 再让供应商二次扩写会稀释或偏离要点；只有作业显式传 prompt_extend 才覆盖。
                if matches!(job.kind, JobKind::Image | JobKind::Video) {
                    if let Some(map) = options.as_object_mut() {
                        if !map.contains_key("prompt_extend")
                            && !map.contains_key("disable_prompt_enhanced")
                        {
                            map.insert("prompt_extend".into(), json!(false));
                        }
                    }
                }
                if job.kind == JobKind::Video && input_bool_or(&job.input, "post_tts", false) {
                    if let Some(map) = options.as_object_mut() {
                        map.entry("generate_audio".to_string())
                            .or_insert_with(|| json!(false));
                    }
                }
                // ComfyUI 工作流里可以用 `{{job_id}}` 命名输出，便于追作业。
                if let Some(map) = options.as_object_mut() {
                    // compiled_negative 已经合并了作业输入 negative 与模型 skill 守卫；
                    // 不能再让 options 里从 input 复制的旧 negative 覆盖它（否则文字守卫、
                    // 英文过滤和 FLUX 的 omit 都会失效）。
                    if compiled_negative.trim().is_empty() {
                        map.remove("negative");
                    } else {
                        map.insert("negative".into(), json!(compiled_negative));
                    }
                    map.entry("job_id")
                        .or_insert_with(|| json!(job.id.to_string()));
                }
                let local_diffusion_edit = job.kind == JobKind::Image
                    && has_image_edit_base(job)
                    && prompt_dialect_for_route(job, route) == PromptDialect::DiffusionTags;
                let mut edit = if job.kind == JobKind::Image {
                    self.image_edit_request(&job.input, prompt, &media_input, local_diffusion_edit)?
                } else {
                    None
                };
                if let Some(current) = edit.as_ref() {
                    media_input.width = current.width;
                    media_input.height = current.height;
                }
                // 本地扩散图生图：只换风格且未显式传 denoise 时自动降低去噪强度，
                // 用底图潜空间保住姿势/构图，而不是把“保持姿势构图”硬塞给 CLIP。
                if local_diffusion_edit
                    && !has_non_empty_str(&job.input, "mask_asset_id")
                    && job.input.get("denoise").is_none()
                    && route.options.get("denoise").is_none()
                {
                    if let Some(denoise) = local_diffusion_edit_denoise(&media_user_request(job)) {
                        if let Some(map) = options.as_object_mut() {
                            map.insert("denoise".into(), json!(denoise));
                        }
                        if let Some(map) =
                            edit.as_mut().and_then(|edit| edit.options.as_object_mut())
                        {
                            map.insert("denoise".into(), json!(denoise));
                        }
                    }
                }
                if local_diffusion_edit {
                    let requested = job
                        .input
                        .get("preserve_face")
                        .and_then(Value::as_bool)
                        .or_else(|| route.options.get("preserve_face").and_then(Value::as_bool))
                        .unwrap_or(true);
                    let preserve_face =
                        requested && !image_edit_requests_face_change(&media_user_request(job));
                    if let Some(map) = options.as_object_mut() {
                        map.insert("preserve_face".into(), json!(preserve_face));
                    }
                    if let Some(map) = edit.as_mut().and_then(|edit| edit.options.as_object_mut()) {
                        map.insert("preserve_face".into(), json!(preserve_face));
                    }
                }
                if let Some(edit) = edit.as_mut() {
                    if let Some(map) = edit.options.as_object_mut() {
                        if compiled_negative.trim().is_empty() {
                            map.remove("negative");
                        } else {
                            map.insert("negative".into(), json!(compiled_negative));
                        }
                        map.entry("job_id")
                            .or_insert_with(|| json!(job.id.to_string()));
                    }
                }
                let require_confirmation = job.input.get("redraw_card").is_some();
                let slot_id = job
                    .input
                    .get(REVISION_ASSET_ID_KEY)
                    .and_then(Value::as_str)
                    .and_then(|raw| raw.parse::<sdw_domain::ids::AssetId>().ok())
                    .and_then(|asset_id| self.assets.slot_for_asset(asset_id))
                    .or_else(|| {
                        job.input
                            .get("asset_id")
                            .and_then(Value::as_str)
                            .and_then(|raw| raw.parse::<sdw_domain::ids::AssetId>().ok())
                            .and_then(|asset_id| self.assets.slot_for_asset(asset_id))
                    })
                    .unwrap_or_default();
                let batch = self
                    .run_media_calls(
                        job.project_id,
                        slot_id,
                        job.id,
                        route,
                        prompt,
                        summary,
                        subject,
                        media_input,
                        options,
                        edit,
                        require_confirmation,
                    )
                    .await?;
                let first = batch.calls.first().ok_or_else(|| {
                    RouteAttemptError::stop(ExecutorError::Failed("模型没有返回生成结果".into()))
                })?;
                let execution = media_execution_metadata(
                    job,
                    route,
                    media_input,
                    &batch,
                    refine_info.as_ref(),
                    prompt.chars().count(),
                    Some(&injected.info),
                );
                let asset_ids: Vec<_> = batch.calls.iter().map(|call| call.asset.id).collect();
                let assets: Vec<Value> = batch
                    .calls
                    .iter()
                    .map(|call| {
                        json!({
                            "index": call.index,
                            "asset_id": call.asset.id,
                            "hash": call.asset.hash,
                            "mime": call.mime,
                            "usage": usage_json(call.usage)
                        })
                    })
                    .collect();
                if let Some(target) = job.input.get("redraw_card") {
                    self.apply_card_redraw(job, target, first)?;
                }
                Ok(json!({
                    "asset_id": first.asset.id,
                    "asset_ids": asset_ids,
                    "assets": assets,
                    "count": batch.invocations,
                    "invocations": batch.invocations,
                    "hash": first.asset.hash,
                    "mime": first.mime,
                    "provider": route.provider.clone(),
                    "model": route.model.clone(),
                    "seed": execution.get("seed").cloned().unwrap_or(Value::Null),
                    "seeds": execution.get("seeds").cloned().unwrap_or_else(|| json!([])),
                    "width": media_input.width,
                    "height": media_input.height,
                    "fps": media_input.fps,
                    "duration_s": media_input.duration_s,
                    "edited": batch.edited,
                    "final_prompt": prompt,
                    "ai_refine": refine_info,
                    "execution": execution,
                    "usage": usage_json(batch.usage)
                }))
            }
            JobKind::Vision => {
                let raw = job
                    .input
                    .get("asset_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        RouteAttemptError::stop(ExecutorError::Failed(
                            "vision 作业输入缺少 asset_id".into(),
                        ))
                    })?;
                let asset_id: sdw_domain::ids::AssetId = raw.parse().map_err(|_| {
                    RouteAttemptError::stop(ExecutorError::Failed(format!("素材 id 不合法: {raw}")))
                })?;
                let file = self.first_frames.read(asset_id).map_err(|error| {
                    RouteAttemptError::stop(ExecutorError::Failed(format!("读取素材失败: {error}")))
                })?;
                let shots_mode = job
                    .input
                    .get("shots")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if shots_mode {
                    return self
                        .run_shot_analysis(job, route, &file, prompt, subject)
                        .await
                        .map_err(RouteAttemptError::stop);
                }
                if !file.mime.starts_with("image/") {
                    return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                        "vision 作业需要图片素材（当前 {}）",
                        file.mime
                    ))));
                }
                if file.bytes.len() > 20 * 1024 * 1024 {
                    return Err(RouteAttemptError::stop(ExecutorError::Failed(
                        "图片素材不能超过 20MB".into(),
                    )));
                }
                let media_input = image_cost_input();
                let ticket = self
                    .costs
                    .authorize_media(route, media_input, summary, subject, Some(job.project_id))
                    .await
                    .map_err(cost_error)?;
                let result = match self
                    .gateway
                    .vision(
                        route,
                        &crate::ports::VisionRequest {
                            bytes: file.bytes,
                            mime: file.mime,
                            prompt: prompt.to_string(),
                            max_tokens: MAX_JOB_OUTPUT_TOKENS,
                        },
                    )
                    .await
                {
                    Ok(result) => result,
                    Err(error) => {
                        self.costs.release(&ticket);
                        return Err(RouteAttemptError::fallback(to_executor_error(error)));
                    }
                };
                self.costs
                    .settle(&ticket, result.usage)
                    .map_err(cost_error)?;
                Ok(json!({
                    "text": result.text,
                    "model": route.model.clone(),
                    "usage": usage_json(result.usage)
                }))
            }
            JobKind::Asr => {
                let raw = job
                    .input
                    .get("asset_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        RouteAttemptError::stop(ExecutorError::Failed(
                            "asr 作业输入缺少 asset_id".into(),
                        ))
                    })?;
                let asset_id: sdw_domain::ids::AssetId = raw.parse().map_err(|_| {
                    RouteAttemptError::stop(ExecutorError::Failed(format!(
                        "音频素材 id 不合法: {raw}"
                    )))
                })?;
                let file = self.first_frames.read(asset_id).map_err(|error| {
                    RouteAttemptError::stop(ExecutorError::Failed(format!(
                        "读取音频素材失败: {error}"
                    )))
                })?;
                if !file.mime.starts_with("audio/") {
                    return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                        "asr 作业需要音频素材（当前 {}）",
                        file.mime
                    ))));
                }
                if file.bytes.len() > 200 * 1024 * 1024 {
                    return Err(RouteAttemptError::stop(ExecutorError::Failed(
                        "音频素材不能超过 200MB".into(),
                    )));
                }
                let seconds = job
                    .input
                    .get("seconds")
                    .or_else(|| job.input.get("duration_s"))
                    .and_then(Value::as_f64)
                    .unwrap_or(60.0)
                    .clamp(0.1, 6.0 * 3600.0);
                let media_input = MediaCostInput {
                    kind: JobKind::Audio,
                    count: 1,
                    duration_s: seconds,
                    width: 0,
                    height: 0,
                    fps: 0,
                };
                let ticket = self
                    .costs
                    .authorize_media(route, media_input, summary, subject, Some(job.project_id))
                    .await
                    .map_err(cost_error)?;
                let transcript = match self
                    .gateway
                    .transcribe(
                        route,
                        &crate::ports::TranscriptionRequest {
                            bytes: file.bytes,
                            filename: format!("audio.{}", extension_for(&file.mime)),
                            mime: file.mime,
                            language: job
                                .input
                                .get("language")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            prompt: (!prompt.is_empty()).then(|| prompt.to_string()),
                            segments: job
                                .input
                                .get("segments")
                                .and_then(Value::as_bool)
                                .unwrap_or(true),
                        },
                    )
                    .await
                {
                    Ok(value) => value,
                    Err(error) => {
                        self.costs.release(&ticket);
                        return Err(RouteAttemptError::fallback(to_executor_error(error)));
                    }
                };
                let usage = crate::ports::UsageStats {
                    media_seconds: if transcript.seconds > 0.0 {
                        transcript.seconds
                    } else {
                        seconds
                    },
                    ..crate::ports::UsageStats::default()
                };
                self.costs.settle(&ticket, usage).map_err(cost_error)?;
                let segments: Vec<Value> = transcript
                    .segments
                    .iter()
                    .map(|segment| {
                        json!({
                            "start": segment.start,
                            "end": segment.end,
                            "text": segment.text,
                        })
                    })
                    .collect();
                Ok(json!({
                    "text": transcript.text,
                    "segments": segments,
                    "model": route.model.clone(),
                    "usage": usage_json(usage)
                }))
            }
            _ => unreachable!("job kind checked above"),
        }
    }
}

impl ModelExecutor {
    fn apply_card_redraw(
        &self,
        job: &Job,
        target: &Value,
        generated: &ImportedMediaCall,
    ) -> Result<(), ExecutorError> {
        let kind = target
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let id = target.get("id").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "style" => {
                let cards = self.cards.as_ref().ok_or_else(|| {
                    ExecutorError::Unavailable("未装配风格卡服务，无法写回重绘结果".into())
                })?;
                let (mut card, builtin) = cards
                    .get_style(id)
                    .map_err(|error| ExecutorError::Failed(error.to_string()))?
                    .ok_or_else(|| ExecutorError::Failed(format!("风格卡 {id} 不存在")))?;
                if builtin {
                    return Err(ExecutorError::Failed(
                        "内置风格卡只读，不能自动写回重绘结果".into(),
                    ));
                }
                let home = self.home.as_deref().ok_or_else(|| {
                    ExecutorError::Unavailable("未装配数据目录，无法保存风格参考图".into())
                })?;
                let bytes = self
                    .first_frames
                    .read(generated.asset.id)
                    .map_err(|error| ExecutorError::Failed(format!("读取重绘素材失败: {error}")))?;
                crate::style_assets::save_generated_frame(
                    home,
                    &card.id,
                    &bytes.mime,
                    &bytes.bytes,
                )
                .map_err(ExecutorError::Failed)?;
                if card.project_id == Some(job.project_id) {
                    card.thumbnail_asset_id = Some(generated.asset.id);
                    cards
                        .update_style(id, card)
                        .map_err(|error| ExecutorError::Failed(error.to_string()))?;
                }
                Ok(())
            }
            "character" => {
                let card_id: CharacterId = id
                    .parse()
                    .map_err(|_| ExecutorError::Failed(format!("角色卡 id 不合法: {id}")))?;
                let characters = self.characters.as_ref().ok_or_else(|| {
                    ExecutorError::Unavailable("未装配角色卡服务，无法写回重绘结果".into())
                })?;
                let card = characters
                    .get(card_id)
                    .map_err(|error| ExecutorError::Failed(error.to_string()))?;
                if card.project_id != Some(job.project_id) {
                    return Err(ExecutorError::Failed("角色卡不属于重绘作业所在工程".into()));
                }
                characters
                    .update(
                        card_id,
                        CharacterInput {
                            name: card.name,
                            appearance: card.appearance,
                            wardrobe: card.wardrobe,
                            consistency: card.consistency,
                            negative: card.negative,
                            ref_asset_ids: card.ref_asset_ids,
                            turnaround_asset_ids: card.turnaround_asset_ids,
                            thumbnail_asset_id: Some(generated.asset.id),
                        },
                    )
                    .map_err(|error| ExecutorError::Failed(error.to_string()))?;
                Ok(())
            }
            other => Err(ExecutorError::Failed(format!(
                "未知的卡片重绘目标: {other}"
            ))),
        }
    }

    /// 把批量生成拆成单次调用。远程路由由网关直接并发；loopback 路由由
    /// `ScheduledModelGateway` 在调用层串行。花费按整单确认、按调用记账和结算。
    #[allow(clippy::too_many_arguments)]
    async fn run_media_calls(
        &self,
        project_id: sdw_domain::ids::ProjectId,
        slot_id: SlotId,
        job_id: sdw_domain::ids::JobId,
        route: &ModelRoute,
        prompt: &str,
        summary: &str,
        subject: &str,
        media_input: MediaCostInput,
        base_options: Value,
        base_edit: Option<ImageEditRequest>,
        require_confirmation: bool,
    ) -> Result<MediaBatchResult, RouteAttemptError> {
        let invocations = media_input.count.max(1);
        let capacity = usize::try_from(invocations)
            .map_err(|_| ExecutorError::Failed("生成数量超出当前平台限制".into()))?;
        let tickets = self
            .costs
            .authorize_media_invocations_with_confirmation(
                route,
                media_input,
                summary,
                subject,
                Some(project_id),
                require_confirmation,
            )
            .await
            .map_err(cost_error)?;
        if tickets.len() != capacity {
            for ticket in &tickets {
                self.costs.release(ticket);
            }
            return Err(RouteAttemptError::stop(ExecutorError::Failed(
                "批量模型调用的花费凭证数量不匹配".into(),
            )));
        }
        let mut tickets = tickets.into_iter();
        let edited = base_edit.is_some();
        let mut calls = Vec::with_capacity(capacity);

        for index in 0..invocations {
            let ticket = tickets
                .next()
                .ok_or_else(|| ExecutorError::Failed("批量模型调用缺少花费凭证".into()))?;
            let options = media_invocation_options(
                &base_options,
                &route.options,
                &route.provider,
                index,
                invocations,
                job_id,
            );
            let recorded_options = options.clone();
            let request = MediaRequest {
                kind: media_input.kind,
                prompt: prompt.to_string(),
                count: 1,
                width: media_input.width,
                height: media_input.height,
                fps: media_input.fps,
                duration_s: media_input.duration_s,
                options: options.clone(),
            };
            let edit = base_edit.as_ref().map(|base| ImageEditRequest {
                bytes: base.bytes.clone(),
                mime: base.mime.clone(),
                mask: base.mask.clone(),
                prompt: base.prompt.clone(),
                width: base.width,
                height: base.height,
                options,
            });
            let route = route.clone();
            let costs = self.costs.clone();
            let gateway = self.gateway.clone();
            calls.push(async move {
                let media = match if let Some(edit) = edit.as_ref() {
                    gateway.edit_image(&route, edit).await
                } else {
                    gateway.media(&route, &request).await
                } {
                    Ok(media) => media,
                    Err(error) => {
                        // 失败调用不留账，也不占用作业预算。
                        costs.release(&ticket);
                        return Err(RouteAttemptError::fallback(to_executor_error(error)));
                    }
                };
                let mut usage = media.usage;
                if usage.media_seconds <= 0.0 && media_input.kind == JobKind::Video {
                    usage.media_seconds = media_input.duration_s;
                }
                costs.settle(&ticket, usage).map_err(cost_error)?;
                Ok((index, media, usage, recorded_options))
            });
        }

        let results = join_all(calls).await;
        let mut imported = Vec::with_capacity(capacity);
        let mut total_usage = UsageStats::default();
        let mut first_error = None;
        for result in results {
            match result {
                Ok((index, media, usage, options)) => {
                    let filename = generated_filename(&media.mime);
                    let asset = self
                        .assets
                        .import_version(project_id, filename, &media.bytes, slot_id)
                        .map_err(|error| {
                            ExecutorError::Failed(format!("生成结果入库失败: {error}"))
                        })?;
                    let labels = generated_asset_labels(
                        job_id,
                        route,
                        media_input,
                        edited,
                        &options,
                        &media.mime,
                    );
                    self.assets
                        .add_generated_labels(asset.id, &labels)
                        .map_err(|error| {
                            ExecutorError::Failed(format!("生成参数标签写入失败: {error}"))
                        })?;
                    merge_usage(&mut total_usage, usage);
                    imported.push(ImportedMediaCall {
                        index,
                        asset,
                        mime: media.mime,
                        usage,
                        options,
                    });
                }
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        if let Some(error) = first_error {
            // 部分调用已成功并入库时不再换模型，避免重复扣费和重复素材。
            let mut error = error;
            error.fallback &= imported.is_empty();
            return Err(error);
        }
        Ok(MediaBatchResult {
            calls: imported,
            usage: total_usage,
            edited,
            invocations,
        })
    }

    /// 解析图片局部重绘的底图/遮罩。没有 `asset_id` 时返回 `None`（普通生成）。
    fn image_edit_request(
        &self,
        input: &Value,
        prompt: &str,
        media: &MediaCostInput,
        local_diffusion: bool,
    ) -> Result<Option<ImageEditRequest>, ExecutorError> {
        let Some(raw) = image_edit_base_id(input) else {
            return Ok(None);
        };
        let base_id: sdw_domain::ids::AssetId = raw
            .parse()
            .map_err(|_| ExecutorError::Failed(format!("底图素材 id 不合法: {raw}")))?;
        let base = self
            .first_frames
            .read(base_id)
            .map_err(|error| ExecutorError::Failed(format!("读取底图素材失败: {error}")))?;
        if !base.mime.starts_with("image/") {
            return Err(ExecutorError::Failed(format!(
                "局部重绘底图必须是图片（当前 {}）",
                base.mime
            )));
        }
        if base.bytes.len() > 20 * 1024 * 1024 {
            return Err(ExecutorError::Failed("底图不能超过 20MB".into()));
        }
        let mask = match input
            .get("mask_asset_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(raw) => {
                let mask_id: sdw_domain::ids::AssetId = raw
                    .parse()
                    .map_err(|_| ExecutorError::Failed(format!("遮罩素材 id 不合法: {raw}")))?;
                let mask = self
                    .first_frames
                    .read(mask_id)
                    .map_err(|error| ExecutorError::Failed(format!("读取遮罩素材失败: {error}")))?;
                if !mask.mime.starts_with("image/") {
                    return Err(ExecutorError::Failed(format!(
                        "遮罩必须是图片（当前 {}）",
                        mask.mime
                    )));
                }
                if mask.bytes.len() > 20 * 1024 * 1024 {
                    return Err(ExecutorError::Failed("遮罩不能超过 20MB".into()));
                }
                Some(mask)
            }
            None => None,
        };
        // 图生图按底图原始比例适配输出尺寸，避免把竖图强拉成方图/横图导致
        // 人物构图被裁切或重排，破坏“保持原人物姿势和构图”。
        //
        // 本地 SD1.5 默认工作流是 512 级别模型：桌面/网页默认会把 1024×1024
        // 传进来，但直接把 1664×928 原图原尺寸喂给 SD1.5 会 OOD 重绘；未显式
        // 改尺寸（仍是默认 1024×1024 + 无 aspect_ratio）时按 512 框缩放且不放大，
        // 保证工作流始终用原图缩放后的潜空间作参考。
        let default_box = input.get("aspect_ratio").is_none()
            && input
                .get("width")
                .and_then(Value::as_u64)
                .unwrap_or(media.width as u64)
                == 1024
            && input
                .get("height")
                .and_then(Value::as_u64)
                .unwrap_or(media.height as u64)
                == 1024;
        let (box_w, box_h) = if local_diffusion && default_box {
            (512u32, 512u32)
        } else {
            (media.width.max(1), media.height.max(1))
        };
        let (mut width, mut height) = (box_w, box_h);
        if let Ok(decoded) = image::load_from_memory(&base.bytes) {
            let (base_w, base_h) = image::GenericImageView::dimensions(&decoded);
            if base_w > 0 && base_h > 0 {
                let mut scale = (box_w as f64 / base_w as f64).min(box_h as f64 / base_h as f64);
                if local_diffusion && default_box {
                    scale = scale.min(1.0);
                }
                let fitted_w = (base_w as f64 * scale).round().max(1.0) as u32;
                let fitted_h = (base_h as f64 * scale).round().max(1.0) as u32;
                width = fitted_w.min(box_w).max(1);
                height = fitted_h.min(box_h).max(1);
                if local_diffusion {
                    // 潜空间尺寸需要 8 的倍数，向下取整避免 VAEEncode/KSampler 尺寸不齐。
                    width = ((width / 8).max(8)) * 8;
                    height = ((height / 8).max(8)) * 8;
                }
            }
        }
        Ok(Some(ImageEditRequest {
            bytes: base.bytes,
            mime: base.mime,
            mask,
            prompt: prompt.to_string(),
            width,
            height,
            options: input.clone(),
        }))
    }

    /// 文本模型生成白模：严格 JSON、校验、失败重试一次。
    async fn run_blockout_plan(
        &self,
        job: &Job,
        route: &crate::ports::ModelRoute,
        prompt: &str,
        subject: &str,
    ) -> Result<Value, ExecutorError> {
        let max_objects = job
            .input
            .get("max_objects")
            .and_then(Value::as_u64)
            .map(|value| value as usize)
            .unwrap_or(30)
            .clamp(1, 60);
        let mut last_raw = String::new();
        let mut last_error = String::new();
        let mut total_usage = crate::ports::UsageStats::default();
        for attempt in 1..=2u32 {
            let request = if attempt == 1 {
                blockout_prompt(prompt, max_objects)
            } else {
                blockout_repair_prompt(prompt, max_objects, &last_raw, &last_error)
            };
            let ticket = self
                .costs
                .authorize_text(
                    route,
                    format!("白模生成作业（第 {attempt} 次）"),
                    request.chars().count(),
                    BLOCKOUT_OUTPUT_TOKENS,
                    subject.to_string(),
                    Some(job.project_id),
                )
                .await
                .map_err(cost_error)?;
            let (raw, usage) = match self
                .gateway
                .chat_with_usage(route, &request, BLOCKOUT_OUTPUT_TOKENS)
                .await
            {
                Ok(value) => value,
                Err(error) => {
                    self.costs.release(&ticket);
                    return Err(to_executor_error(error));
                }
            };
            self.costs.settle(&ticket, usage).map_err(cost_error)?;
            total_usage.prompt_tokens += usage.prompt_tokens;
            total_usage.completion_tokens += usage.completion_tokens;
            total_usage.media_seconds += usage.media_seconds;
            total_usage.characters += usage.characters;
            match parse_blockout_scene(&raw) {
                Ok(scene) => {
                    return Ok(json!({
                        "scene": scene,
                        "attempts": attempt,
                        "model": route.model,
                        "usage": usage_json(total_usage)
                    }))
                }
                Err(error) => {
                    last_raw = raw;
                    last_error = error;
                }
            }
        }
        Err(ExecutorError::Failed(format!(
            "白模 JSON 两次都不合法：{last_error}"
        )))
    }

    /// 把首尾帧和参考素材解析成 data URL。
    ///
    /// 首尾帧支持图片素材和视频素材：
    /// - 首帧引用视频时取该视频的**尾帧**（继续生成下一个视频）；
    /// - 末帧引用视频时取该视频的**首帧**（向前补生成上一个视频）。
    /// 参考图（底图、角色三视图/角色参考、场景、道具等）写入
    /// `options.reference_images`，由各供应商网关按自己的协议发送。
    fn media_options(&self, job: &Job, route: &ModelRoute) -> Result<Value, ExecutorError> {
        let input = &job.input;
        const MAX_FRAME_BYTES: usize = 20 * 1024 * 1024;
        const MAX_VIDEO_BYTES: usize = 1024 * 1024 * 1024;
        let mut options = input.clone();
        // 统一参数别名归一化：Agent/不同界面可能传 negative_prompt，供应商网关统一读 negative。
        if let Some(map) = options.as_object_mut() {
            if !map
                .get("negative")
                .and_then(Value::as_str)
                .is_some_and(|value| !value.trim().is_empty())
            {
                if let Some(negative) = map
                    .get("negative_prompt")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                {
                    map.insert("negative".into(), Value::String(negative));
                }
            }
        }
        for (input_key, option_key, label, video_last_frame) in [
            ("first_frame_asset_id", "first_frame_image", "首帧", true),
            ("last_frame_asset_id", "last_frame_image", "末帧", false),
        ] {
            let Some(raw) = input
                .get(input_key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let id: sdw_domain::ids::AssetId = raw
                .parse()
                .map_err(|_| ExecutorError::Failed(format!("{label}素材 id 不合法: {raw}")))?;
            let file = self
                .first_frames
                .read(id)
                .map_err(|error| ExecutorError::Failed(format!("读取{label}素材失败: {error}")))?;
            let frame = if file.mime.starts_with("image/") {
                if file.bytes.len() > MAX_FRAME_BYTES {
                    return Err(ExecutorError::Failed(format!("{label}图片不能超过 20MB")));
                }
                file
            } else if file.mime.starts_with("video/") {
                if file.bytes.len() > MAX_VIDEO_BYTES {
                    return Err(ExecutorError::Failed(format!(
                        "{label}引用的视频不能超过 1GB"
                    )));
                }
                let extension = video_extension_for_mime(&file.mime);
                let bytes = if video_last_frame {
                    self.frames.extract_last(&file.bytes, extension)
                } else {
                    self.frames.extract(&file.bytes, extension, 0.0)
                }
                .map_err(|error| {
                    ExecutorError::Failed(format!("从视频抽取{label}失败: {error}"))
                })?;
                if bytes.bytes.len() > MAX_FRAME_BYTES {
                    return Err(ExecutorError::Failed(format!(
                        "抽取的{label}帧不能超过 20MB"
                    )));
                }
                bytes
            } else {
                return Err(ExecutorError::Failed(format!(
                    "{label}素材必须是图片或视频（当前 {}）",
                    file.mime
                )));
            };
            if !frame.mime.starts_with("image/") {
                return Err(ExecutorError::Failed(format!(
                    "{label}必须是图片（当前 {}）",
                    frame.mime
                )));
            }
            let encoded = base64::engine::general_purpose::STANDARD.encode(&frame.bytes);
            options[option_key] = json!(format!("data:{};base64,{}", frame.mime, encoded));
        }
        if matches!(job.kind, JobKind::Image | JobKind::Video) {
            let refs = collect_job_references(
                job,
                self.projects.as_deref(),
                self.characters.as_deref(),
                max_reference_images(route, job.kind),
            )?;
            let mut resolved = Vec::new();
            for reference in refs {
                let file = self
                    .first_frames
                    .read(reference.asset_id)
                    .map_err(|error| {
                        ExecutorError::Failed(format!(
                            "读取参考图「{}」失败: {error}",
                            reference.description
                        ))
                    })?;
                if !file.mime.starts_with("image/") {
                    return Err(ExecutorError::Failed(format!(
                        "参考图「{}」必须是图片（当前 {}）",
                        reference.description, file.mime
                    )));
                }
                if file.bytes.len() > MAX_FRAME_BYTES {
                    return Err(ExecutorError::Failed(format!(
                        "参考图「{}」不能超过 20MB",
                        reference.description
                    )));
                }
                let encoded = base64::engine::general_purpose::STANDARD.encode(&file.bytes);
                resolved.push(json!({
                    "asset_id": reference.asset_id.to_string(),
                    "label": reference.label,
                    "role": reference.role,
                    "description": reference.description,
                    "image_url": format!("data:{};base64,{}", file.mime, encoded),
                }));
            }
            if !resolved.is_empty() {
                if let Some(map) = options.as_object_mut() {
                    map.insert("reference_images".into(), Value::Array(resolved));
                }
            }
        }
        Ok(options)
    }
}

fn video_extension_for_mime(mime: &str) -> &'static str {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "video/webm" => "webm",
        "video/quicktime" | "video/mov" => "mov",
        "video/x-matroska" | "video/mkv" => "mkv",
        "video/x-msvideo" | "video/avi" => "avi",
        _ => "mp4",
    }
}

fn kind_key(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Text => "text",
        JobKind::Image => "image",
        JobKind::Video => "video",
        JobKind::Audio => "audio",
        JobKind::Asr => "asr",
        JobKind::Vision => "vision",
        JobKind::Other => "other",
    }
}

fn model_requirement_for_job(
    job: &Job,
    projects: Option<&dyn ProjectRepo>,
    cards: Option<&ResourceCardService>,
) -> Result<ModelRouteRequirement, ExecutorError> {
    let mut requirement = ModelRouteRequirement::for_kind(job.kind);
    requirement = match job.kind {
        JobKind::Image if image_edit_base_id(&job.input).is_some() => {
            requirement.with_image_input()
        }
        JobKind::Video
            if has_non_empty_str(&job.input, "first_frame_asset_id")
                || has_non_empty_str(&job.input, "last_frame_asset_id") =>
        {
            requirement.with_image_input()
        }
        _ => requirement,
    };
    if matches!(job.kind, JobKind::Image | JobKind::Video) {
        if let Some(cards) = cards {
            if let Some(style_id) = style_id_for_job(job, projects)? {
                if let Some((mut card, _)) = cards
                    .get_style(&style_id)
                    .map_err(|error| ExecutorError::Failed(format!("读取风格卡失败: {error}")))?
                {
                    fill_style_model_orders(&mut card);
                    let family = StyleFamily::from_card(&card);
                    let model_order = if job.kind == JobKind::Image {
                        card.image_model_order
                    } else {
                        card.video_model_order
                    };
                    requirement = requirement
                        .with_style_family(Some(family))
                        .with_model_order(model_order);
                }
            }
        }
    }
    Ok(prefer_job_models(requirement, &job.input))
}

fn prefer_job_models(requirement: ModelRouteRequirement, input: &Value) -> ModelRouteRequirement {
    let Some(model) = input
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|model| !model.is_empty())
    else {
        return requirement;
    };
    let preferred = input
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|provider| !provider.is_empty())
        .map(|provider| format!("{provider}:{model}"))
        .unwrap_or_else(|| model.to_string());
    let mut requirement = requirement;
    let mut order = Vec::with_capacity(requirement.model_order.len() + 1);
    order.push(preferred);
    order.extend(std::mem::take(&mut requirement.model_order));
    requirement.with_model_order(order)
}

fn prioritize_job_routes(routes: Vec<ModelRoute>, input: &Value) -> Vec<ModelRoute> {
    let model = input
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|model| !model.is_empty());
    let provider = input
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|provider| !provider.is_empty());
    if model.is_none() && provider.is_none() {
        return routes;
    }
    let matched = if let Some(model) = model {
        let exact = provider.and_then(|provider| {
            routes.iter().position(|route| {
                route.provider.eq_ignore_ascii_case(provider)
                    && route.model.eq_ignore_ascii_case(model)
            })
        });
        exact.or_else(|| {
            routes
                .iter()
                .position(|route| route.model.eq_ignore_ascii_case(model))
        })
    } else {
        provider.and_then(|provider| {
            routes
                .iter()
                .position(|route| route.provider.eq_ignore_ascii_case(provider))
        })
    };
    let Some(index) = matched else {
        return routes;
    };
    let mut routes = routes;
    let preferred = routes.remove(index);
    routes.insert(0, preferred);
    routes
}

fn style_id_for_job(
    job: &Job,
    projects: Option<&dyn ProjectRepo>,
) -> Result<Option<String>, ExecutorError> {
    if let Some(target) = job.input.get("redraw_card") {
        if target.get("kind").and_then(Value::as_str) == Some("style") {
            if let Some(id) = target
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
            {
                return Ok(Some(id.to_string()));
            }
        }
    }
    if !input_bool_or(&job.input, "include_style_card", !has_image_edit_base(job)) {
        return Ok(None);
    }
    let from_input = input_string(&job.input, "style_id");
    if !from_input.is_empty() {
        return Ok(Some(from_input));
    }
    Ok(project_creative_for_job(job, projects)?
        .map(|creative| creative.visual_style_id.trim().to_string())
        .filter(|id| !id.is_empty()))
}

fn has_non_empty_str(value: &Value, key: &str) -> bool {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|text| !text.is_empty())
}

fn image_cost_input() -> MediaCostInput {
    MediaCostInput {
        kind: JobKind::Image,
        count: 1,
        duration_s: 0.0,
        width: 1024,
        height: 1024,
        fps: 0,
    }
}

/// 视频 MIME → 临时文件扩展名，供 ffmpeg 识别容器。
fn video_extension_for(mime: &str) -> &'static str {
    match mime {
        "video/quicktime" => "mov",
        "video/x-matroska" => "mkv",
        "video/webm" => "webm",
        "video/x-msvideo" => "avi",
        "video/mpeg" => "mpeg",
        _ => "mp4",
    }
}

fn shot_evidence_value(evidence: &ShotMotionEvidence) -> Value {
    json!({
        "sampled_frames": evidence.sampled_frames,
        "sample_interval_s": evidence.sample_interval_s,
        "mean_luma": evidence.mean_luma,
        "mean_frame_diff": evidence.mean_frame_diff,
        "changed_pixel_ratio": evidence.changed_pixel_ratio,
        "freeze_ratio": evidence.freeze_ratio,
        "global_shift_x_pct_per_s": evidence.global_shift_x_pct_per_s,
        "global_shift_y_pct_per_s": evidence.global_shift_y_pct_per_s,
        "motion_hint": evidence.motion_hint.as_str(),
    })
}

fn shot_vision_prompt(
    base: &str,
    evidence: Option<&ShotMotionEvidence>,
    motion_failed: bool,
) -> String {
    if evidence.is_none() && !motion_failed {
        return base.to_string();
    }
    let mut prompt = String::from("【本地运动取证】\n");
    if let Some(evidence) = evidence {
        prompt.push_str(&format!(
            "镜头 {:.3}s–{:.3}s；抽样 {} 帧，间隔 {:.3}s；平均亮度 {:.1}/255；相邻帧平均绝对差 {:.2}/255；变化像素比例 {:.1}%；冻结帧对比例 {:.1}%；全局平移速率 x={:.2}%/s，y={:.2}%/s；运动提示 {}。\n",
            evidence.start_s,
            evidence.end_s,
            evidence.sampled_frames,
            evidence.sample_interval_s,
            evidence.mean_luma,
            evidence.mean_frame_diff,
            evidence.changed_pixel_ratio * 100.0,
            evidence.freeze_ratio * 100.0,
            evidence.global_shift_x_pct_per_s,
            evidence.global_shift_y_pct_per_s,
            evidence.motion_hint.as_str(),
        ));
        let rule = match evidence.motion_hint {
            ShotMotionHint::InsufficientSamples => {
                "抽样帧不足，不能用运动证据判断静帧或运动，必须明确不确定性。"
            }
            ShotMotionHint::Frozen => {
                "连续抽样帧几乎不变。除有明确反证外应判 static_hold，禁止仅凭运动把它判为实拍、AI 生成视频、数字人或 3D 镜头；有反证时必须写清证据并降低置信度。"
            }
            ShotMotionHint::GlobalShift => {
                "存在显著全局平移信号，可能来自静图推拉，也可能来自实拍/生成镜头运镜；必须结合画面细节、边缘残差和其他证据判断，不能只凭这一项直接判 still_motion。"
            }
            ShotMotionHint::Moving => {
                "存在可测的画面变化，不得判为 static_hold；继续根据画面内容判断实拍、生成、渲染或动画。"
            }
        };
        prompt
            .push_str("约束：这些是 64×36 灰度帧的近似测量，只证明画面变化，不直接证明制作来源。");
        prompt.push_str(rule);
        prompt.push('\n');
    } else if motion_failed {
        prompt.push_str(
            "本地运动取证不可用。不要声称已经测量冻结比例、帧差或平移速率；只能按当前画面判断，并把不确定性写明。\n",
        );
    }
    prompt.push_str("【任务】\n");
    prompt.push_str(base);
    prompt
}

/// 镜头太多时等距抽样，保证覆盖整段视频且最多 `max` 个。
fn pick_shot_indices(shot_count: usize, max: usize) -> Vec<usize> {
    if shot_count <= max {
        return (0..shot_count).collect();
    }
    (0..max).map(|index| index * shot_count / max).collect()
}

fn extension_for(mime: &str) -> &'static str {
    match mime {
        "audio/mpeg" => "mp3",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/flac" => "flac",
        "audio/mp4" | "audio/aac" => "m4a",
        _ => "wav",
    }
}

fn short_prompt(prompt: &str) -> String {
    let mut out: String = prompt.chars().take(40).collect();
    if prompt.chars().count() > 40 {
        out.push('…');
    }
    out
}

fn parse_aspect_ratio(value: &str) -> Option<f64> {
    let value = value.trim();
    if value.is_empty()
        || value.eq_ignore_ascii_case("auto")
        || value.eq_ignore_ascii_case("adaptive")
    {
        return None;
    }
    let (left, right) = value.split_once(':').or_else(|| value.split_once('/'))?;
    let width: f64 = left.trim().parse().ok()?;
    let height: f64 = right.trim().parse().ok()?;
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let ratio = width / height;
    ((0.2..=5.0).contains(&ratio)).then_some(ratio)
}

/// 统一参数里只给了 `aspect_ratio`、没给宽高时，按任务类型的默认画布换算成
/// 像素宽高；后续各供应商再各自把宽高转换成 size / ratio / resolution。
fn aspect_ratio_dimensions(kind: JobKind, ratio: f64) -> (u32, u32) {
    let round_to = |value: f64, step: f64| -> u32 {
        ((value.max(step) / step).round() * step).max(step) as u32
    };
    if kind == JobKind::Video {
        // 以短边 720 为默认档：16:9→1280x720，9:16→720x1280，1:1→720x720。
        let (width, height) = if ratio >= 1.0 {
            (720.0 * ratio, 720.0)
        } else {
            (720.0, 720.0 / ratio)
        };
        (round_to(width, 2.0), round_to(height, 2.0))
    } else {
        // 图片以约 1024×1024 面积保持画幅，例如 16:9→1360x768。
        let area = 1024.0 * 1024.0;
        let width = (area * ratio).sqrt();
        let height = (area / ratio).sqrt();
        (round_to(width, 16.0), round_to(height, 16.0))
    }
}

fn media_input(input: &Value, kind: JobKind) -> MediaCostInput {
    let count = input
        .get("n")
        .or_else(|| input.get("count"))
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1);
    let explicit_width = input.get("width").and_then(Value::as_u64);
    let explicit_height = input.get("height").and_then(Value::as_u64);
    let ratio = input
        .get("aspect_ratio")
        .and_then(Value::as_str)
        .and_then(parse_aspect_ratio);
    let (default_width, default_height) = ratio
        .map(|ratio| aspect_ratio_dimensions(kind, ratio))
        .unwrap_or_else(|| {
            if kind == JobKind::Video {
                (1280, 720)
            } else {
                (1024, 1024)
            }
        });
    let width = explicit_width
        .or_else(|| {
            explicit_height
                .zip(ratio)
                .map(|(height, ratio)| (height as f64 * ratio).round() as u64)
        })
        .unwrap_or(default_width as u64)
        .clamp(1, 8192) as u32;
    let height = explicit_height
        .or_else(|| {
            explicit_width
                .zip(ratio)
                .map(|(width, ratio)| (width as f64 / ratio).round() as u64)
        })
        .unwrap_or(default_height as u64)
        .clamp(1, 8192) as u32;
    let fps = input
        .get("fps")
        .and_then(Value::as_u64)
        .unwrap_or(24)
        .clamp(1, 120) as u32;
    let duration_s = input
        .get("seconds")
        .or_else(|| input.get("duration_s"))
        .and_then(Value::as_f64)
        .or_else(|| {
            input
                .get("frames")
                .and_then(Value::as_u64)
                .filter(|frames| *frames > 0)
                .map(|frames| frames as f64 / fps as f64)
        })
        .unwrap_or(if kind == JobKind::Video { 6.0 } else { 0.0 })
        .max(if kind == JobKind::Video { 0.1 } else { 0.0 });

    MediaCostInput {
        kind,
        count,
        duration_s,
        width,
        height,
        fps,
    }
}

fn cost_error(error: AppError) -> ExecutorError {
    match error {
        AppError::Unavailable(message) => ExecutorError::Unavailable(message),
        other => ExecutorError::Failed(other.to_string()),
    }
}

fn blockout_prompt(user: &str, max_objects: usize) -> String {
    let min = max_objects.clamp(1, 6);
    format!(
        r##"你是 3D 白模（blockout）场景生成器。只输出一个 JSON 对象，不要 markdown 代码块、不要解释、不要多余文字。

JSON 结构：
{{"version":1,"camera":{{"position":[5,4,8],"target":[0,1,0],"fov":45}},"objects":[{{"id":"hero","type":"box","position":[0,0.9,0],"rotation":[0,0,0],"size":[0.8,1.8,0.6],"color":"#d7dde5","name":"主体"}}],"lights":[{{"position":[6,10,6],"intensity":1.4,"color":"#ffffff"}}]}}

硬性约束：
- type 只能是 box / plane / cylinder；没有材质、贴图、装饰细节
- 对象 {min}–{max_objects} 个；id 唯一，只用字母/数字/下划线/短横线
- y 轴向上，单位米；地面用 plane（size 的 x/z 是长宽），人物/道具用 box 或 cylinder
- size 三个数都大于 0；position/rotation 是三个有限数字，rotation 单位是角度
- color 只能是 #rrggbb，可省略；灯光 1–3 盏，intensity 0–10
- camera.fov 10–120，position 不能和 target 重合
- 只定空间关系，不追求好看；够约束图像/视频生成即可

用户描述：{user}
"##
    )
}

fn blockout_repair_prompt(user: &str, max_objects: usize, previous: &str, error: &str) -> String {
    let previous: String = previous.chars().take(4000).collect();
    format!(
        r##"{}

上一次输出不合法：{error}
上一次输出：
{previous}

请严格按上面的 JSON 结构重新输出，只输出修正后的 JSON 对象，不要解释。"##,
        blockout_prompt(user, max_objects)
    )
}

fn parse_blockout_scene(raw: &str) -> Result<sdw_domain::blockout::BlockoutScene, String> {
    let text = strip_code_fence(raw);
    let start = text
        .find('{')
        .ok_or_else(|| "输出里没有 JSON 对象".to_string())?;
    let end = text
        .rfind('}')
        .ok_or_else(|| "输出里没有 JSON 对象".to_string())?;
    if end <= start {
        return Err("输出里没有完整的 JSON 对象".into());
    }
    let raw: Value =
        serde_json::from_str(&text[start..=end]).map_err(|e| format!("JSON 解析失败: {e}"))?;
    let normalized = normalize_blockout_scene(&raw);
    let scene: sdw_domain::blockout::BlockoutScene =
        serde_json::from_value(normalized).map_err(|e| format!("白模结构不合法: {e}"))?;
    scene.validate().map_err(|e| e.to_string())?;
    Ok(scene)
}

/// 模型常见的轻微偏差（2 元数组、cube/ground 别名、多余材质字段）在这里收敛；
/// 强校验仍在 domain。这样既不让小毛病打断生成，也不放松手写 API 的约束。
fn normalize_blockout_scene(value: &Value) -> Value {
    use serde_json::Value as Json;

    let mut scene = serde_json::Map::new();
    scene.insert("version".into(), json!(1));
    scene.insert(
        "camera".into(),
        Json::Object(normalize_camera(value.get("camera"))),
    );
    let mut ids = std::collections::BTreeSet::new();
    let objects = value
        .get("objects")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .enumerate()
                .filter_map(|(index, item)| {
                    normalize_object(item, index, &mut ids).map(Json::Object)
                })
                .collect()
        })
        .unwrap_or_default();
    scene.insert("objects".into(), Json::Array(objects));
    let lights = value
        .get("lights")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .take(8)
                .map(|item| Json::Object(normalize_light(item)))
                .collect()
        })
        .unwrap_or_default();
    scene.insert("lights".into(), Json::Array(lights));
    Json::Object(scene)
}

fn normalize_camera(value: Option<&Value>) -> serde_json::Map<String, Value> {
    let mut camera = serde_json::Map::new();
    let position = value
        .and_then(|camera| camera.get("position"))
        .map(|value| normalize_vec(value, 3, [5.0, 4.0, 8.0], false))
        .unwrap_or([5.0, 4.0, 8.0]);
    let mut target = value
        .and_then(|camera| camera.get("target"))
        .map(|value| normalize_vec(value, 3, [0.0, 1.0, 0.0], false))
        .unwrap_or([0.0, 1.0, 0.0]);
    if position == target {
        target = [position[0], position[1] + 1.0, position[2] + 1.0];
    }
    let fov = value
        .and_then(|camera| camera.get("fov"))
        .and_then(Value::as_f64)
        .filter(|fov| fov.is_finite())
        .unwrap_or(45.0)
        .clamp(10.0, 120.0);
    camera.insert("position".into(), json!(position));
    camera.insert("target".into(), json!(target));
    camera.insert("fov".into(), json!(fov));
    camera
}

fn normalize_object(
    value: &Value,
    index: usize,
    ids: &mut std::collections::BTreeSet<String>,
) -> Option<serde_json::Map<String, Value>> {
    let raw = value.as_object()?;
    let mut object = serde_json::Map::new();
    let mut id = raw
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("obj_{}", index + 1));
    while !ids.insert(id.clone()) {
        id = format!("{id}_{}", index + 1);
    }
    object.insert("id".into(), json!(id));
    let kind = raw
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("box")
        .trim()
        .to_lowercase();
    let kind = match kind.as_str() {
        "plane" | "ground" | "floor" | "quad" => "plane",
        "cylinder" | "circle" | "pillar" | "tube" => "cylinder",
        _ => "box",
    };
    object.insert("type".into(), json!(kind));
    object.insert(
        "position".into(),
        json!(raw
            .get("position")
            .map(|value| normalize_vec(value, 3, [0.0, 0.0, 0.0], false))
            .unwrap_or([0.0, 0.0, 0.0])),
    );
    object.insert(
        "rotation".into(),
        json!(raw
            .get("rotation")
            .map(|value| normalize_vec(value, 3, [0.0, 0.0, 0.0], false))
            .unwrap_or([0.0, 0.0, 0.0])),
    );
    let mut size = raw
        .get("size")
        .map(|value| normalize_vec(value, 3, [1.0, 1.0, 1.0], kind == "plane"))
        .unwrap_or([1.0, 1.0, 1.0]);
    for item in &mut size {
        if !item.is_finite() || *item <= 0.0 {
            *item = 0.1;
        }
        *item = item.min(1000.0);
    }
    object.insert("size".into(), json!(size));
    if let Some(color) = raw.get("color").and_then(Value::as_str) {
        if let Some(color) = normalize_color(color) {
            object.insert("color".into(), json!(color));
        }
    }
    if let Some(name) = raw.get("name").and_then(Value::as_str) {
        let name: String = name.trim().chars().take(60).collect();
        if !name.is_empty() {
            object.insert("name".into(), json!(name));
        }
    }
    Some(object)
}

fn normalize_light(value: &Value) -> serde_json::Map<String, Value> {
    let mut light = serde_json::Map::new();
    let position = value
        .get("position")
        .map(|value| normalize_vec(value, 3, [6.0, 10.0, 6.0], false))
        .unwrap_or([6.0, 10.0, 6.0]);
    let intensity = value
        .get("intensity")
        .and_then(Value::as_f64)
        .filter(|intensity| intensity.is_finite())
        .unwrap_or(1.2)
        .clamp(0.0, 10.0);
    light.insert("position".into(), json!(position));
    light.insert("intensity".into(), json!(intensity));
    if let Some(color) = value.get("color").and_then(Value::as_str) {
        if let Some(color) = normalize_color(color) {
            light.insert("color".into(), json!(color));
        }
    }
    light
}

fn normalize_vec(value: &Value, length: usize, default: [f64; 3], plane_size: bool) -> [f64; 3] {
    let mut out = default;
    if let Some(number) = value.as_f64() {
        return [number, number, number];
    }
    let Some(items) = value.as_array() else {
        return out;
    };
    for (index, item) in items.iter().take(length).enumerate() {
        if let Some(number) = item.as_f64() {
            if number.is_finite() {
                out[index] = number;
            }
        }
    }
    if items.len() == 2 && length == 3 {
        if plane_size {
            // plane 的 size 是 [宽, 占位, 深]。
            out[2] = out[1];
            out[1] = 1.0;
        } else {
            // 位置/旋转补 0；box 尺寸补默认深度 1。
            out[2] = if default[2] != 0.0 { default[2] } else { 0.0 };
        }
    }
    if items.len() == 1 && length == 3 {
        out = [out[0], out[0], out[0]];
    }
    out
}

fn normalize_color(raw: &str) -> Option<String> {
    let value = raw.trim().to_lowercase();
    let hex = value.strip_prefix('#').unwrap_or(&value);
    match hex.len() {
        6 if hex.chars().all(|c| c.is_ascii_hexdigit()) => Some(format!("#{hex}")),
        3 if hex.chars().all(|c| c.is_ascii_hexdigit()) => {
            let expanded: String = hex.chars().flat_map(|c| [c, c]).collect();
            Some(format!("#{expanded}"))
        }
        _ => None,
    }
}

fn strip_code_fence(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let body = rest.split_once('\n').map(|(_, body)| body).unwrap_or(rest);
        if let Some((body, _)) = body.rsplit_once("```") {
            return body.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn prompt_from_input(input: &Value) -> Result<String, ExecutorError> {
    if let Some(prompt) = input
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(prompt.to_string());
    }
    if let Some(raw) = input.get("prompt_request") {
        let request: PromptRequest = serde_json::from_value(raw.clone())
            .map_err(|e| ExecutorError::Failed(format!("prompt_request 不合法: {e}")))?;
        let plan = sdw_domain::prompt::compile(&request)
            .map_err(|e| ExecutorError::Failed(e.to_string()))?;
        return Ok(plan.positive);
    }
    Err(ExecutorError::Failed(
        "作业输入缺少非空 prompt 或 prompt_request".into(),
    ))
}

fn input_string(input: &Value, key: &str) -> String {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn input_string_list(input: &Value, key: &str) -> Vec<String> {
    match input.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::String(raw)) => raw
            .split([',', '，', '\n'])
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn input_character_ids(input: &Value) -> Vec<CharacterId> {
    input
        .get("character_ids")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|raw| raw.parse::<CharacterId>().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn project_creative_for_job(
    job: &Job,
    projects: Option<&dyn ProjectRepo>,
) -> Result<Option<ProjectCreative>, ExecutorError> {
    let Some(projects) = projects else {
        return Ok(None);
    };
    let project = projects
        .get(&job.project_id)
        .map_err(|error| ExecutorError::Failed(format!("读取工程失败: {error}")))?;
    Ok(project.map(|project| project.creative))
}

fn input_bool_or(input: &Value, key: &str, default: bool) -> bool {
    input.get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// 图片编辑的底图：审阅修改作业用 `revision_asset_id` 指向被修改素材（优先），
/// 普通图生图/局部重绘用 `asset_id`。两者任一存在都按图生图/编辑处理，不能退化成文生图。
fn image_edit_base_id(input: &Value) -> Option<&str> {
    [REVISION_ASSET_ID_KEY, "asset_id"].iter().find_map(|key| {
        input
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    })
}

fn has_image_edit_base(job: &Job) -> bool {
    job.kind == JobKind::Image && image_edit_base_id(&job.input).is_some()
}

fn wants_ai_refine(job: &Job) -> bool {
    if !matches!(job.kind, JobKind::Image | JobKind::Video) {
        return false;
    }
    // 图片/视频（含图生图/图片改写）默认开启豆包式自动提示词优化；
    // 显式传 ai_refine=false 可关闭并走确定性编译。
    input_bool_or(&job.input, "ai_refine", true)
}

#[derive(Debug, Clone)]
struct ReferenceSpec {
    asset_id: AssetId,
    role: String,
    label: String,
    description: String,
}

/// 单个供应商单次请求最多能接收的参考图数量（含图生图底图）。
fn max_reference_images(route: &ModelRoute, kind: JobKind) -> usize {
    let provider = route.provider.to_ascii_lowercase();
    let model = route.model.to_ascii_lowercase();
    match provider.as_str() {
        "ark" => {
            if model.contains("seedance") {
                9
            } else if model.contains("seedream-5-5") || model.contains("seedream-5.5") {
                14
            } else if model.contains("seedream-5-0-lite") || model.contains("seedream-5.0-lite") {
                14
            } else if model.contains("seedream") {
                10
            } else {
                0
            }
        }
        "minimax" => {
            if model.contains("hailuo") || model.contains("t2v-01") || model.contains("i2v-01") {
                0
            } else if kind == JobKind::Video {
                9
            } else if model.contains("h3-image") || model.contains("h3_image") {
                16
            } else {
                0
            }
        }
        "bailian" => {
            if model.contains("qwen-image-2.1") || model.contains("qwen_image_2.1") {
                10
            } else if model.contains("qwen-image") || model.contains("qwen_image") {
                3
            } else {
                0
            }
        }
        // 内置 ComfyUI 工作流目前没有多参考图占位符，不把参考图写进提示词冒充已发送。
        "comfyui" | "comfy_local" | "h3_local" => 0,
        // OpenAI-compatible 视频只映射首尾帧，没有多参考图字段；图片走 images/edits 多图。
        _ => {
            if kind == JobKind::Video {
                0
            } else {
                9
            }
        }
    }
}

fn normalize_reference_role(raw: &str) -> String {
    let role = raw.trim().to_ascii_lowercase();
    if role.is_empty() {
        "reference".into()
    } else {
        role
    }
}

fn reference_role_description(role: &str, zh: bool) -> &'static str {
    let role = role.trim().to_ascii_lowercase();
    if zh {
        match role.as_str() {
            "base" | "edit_base" => "底图",
            "character_turnaround" | "turnaround" => "角色三视图",
            "character_reference" | "character" | "face_lock" => "角色参考",
            "scene" => "场景参考",
            "prop" => "道具参考",
            "style" => "风格参考",
            "first_frame" => "首帧",
            "last_frame" => "末帧",
            _ => "参考图",
        }
    } else {
        match role.as_str() {
            "base" | "edit_base" => "base image",
            "character_turnaround" | "turnaround" => "character turnaround",
            "character_reference" | "character" | "face_lock" => "character reference",
            "scene" => "scene reference",
            "prop" => "prop reference",
            "style" => "style reference",
            "first_frame" => "first frame",
            "last_frame" => "last frame",
            _ => "reference image",
        }
    }
}

fn push_reference_spec(
    specs: &mut Vec<(AssetId, String, String)>,
    seen: &mut std::collections::HashSet<AssetId>,
    limit: usize,
    asset_id: AssetId,
    role: String,
    description: String,
) {
    if specs.len() >= limit || !seen.insert(asset_id) {
        return;
    }
    specs.push((asset_id, normalize_reference_role(&role), description));
}

fn collect_job_references(
    job: &Job,
    projects: Option<&dyn ProjectRepo>,
    characters: Option<&CharacterService>,
    limit: usize,
) -> Result<Vec<ReferenceSpec>, ExecutorError> {
    let explicit_count = job
        .input
        .get("reference_assets")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0)
        + match job.input.get("reference_asset_ids") {
            Some(Value::Array(items)) => items.len(),
            Some(Value::String(raw)) if !raw.trim().is_empty() => raw
                .split([',', '，', '\n'])
                .filter(|item| !item.trim().is_empty())
                .count(),
            _ => 0,
        };
    let input_has_references = explicit_count > 0;
    if limit == 0 {
        if input_has_references {
            return Err(ExecutorError::Failed(
                "当前模型/路由不支持多参考图，请改用支持参考图的模型或去掉 reference_assets/reference_asset_ids".into(),
            ));
        }
        return Ok(Vec::new());
    }
    let base_count = usize::from(has_image_edit_base(job));
    if explicit_count + base_count > limit {
        return Err(ExecutorError::Failed(format!(
            "当前模型最多支持 {limit} 张参考图（含底图），实际传了 {} 张，请减少参考图",
            explicit_count + base_count
        )));
    }
    let video_has_frames = job.kind == JobKind::Video
        && (has_non_empty_str(&job.input, "first_frame_asset_id")
            || has_non_empty_str(&job.input, "last_frame_asset_id"));
    if video_has_frames {
        if input_has_references {
            return Err(ExecutorError::Failed(
                "视频首尾帧模式与多参考图模式互斥：请去掉 first_frame_asset_id/last_frame_asset_id 或去掉参考图".into(),
            ));
        }
        // 首尾帧模式已经由首帧/尾帧确定身份和构图，不再注入角色参考图。
        return Ok(Vec::new());
    }
    let mut specs: Vec<(AssetId, String, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();

    if job.kind == JobKind::Image {
        if let Some(asset_id) = image_edit_base_id(&job.input) {
            if let Ok(asset_id) = asset_id.parse::<AssetId>() {
                push_reference_spec(
                    &mut specs,
                    &mut seen,
                    limit,
                    asset_id,
                    "base".into(),
                    "底图".into(),
                );
            }
        }
    }

    if let Some(items) = job.input.get("reference_assets").and_then(Value::as_array) {
        for item in items {
            if specs.len() >= limit {
                break;
            }
            let Some(raw_id) = item
                .get("asset_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let asset_id: AssetId = raw_id
                .parse()
                .map_err(|_| ExecutorError::Failed(format!("参考素材 id 不合法: {raw_id}")))?;
            let role = item
                .get("role")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| "reference".into());
            let description = item
                .get("description")
                .or_else(|| item.get("label"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| reference_role_description(&role, true).to_string());
            push_reference_spec(&mut specs, &mut seen, limit, asset_id, role, description);
        }
    }

    for raw_id in input_string_list(&job.input, "reference_asset_ids") {
        let asset_id: AssetId = raw_id
            .parse()
            .map_err(|_| ExecutorError::Failed(format!("参考素材 id 不合法: {raw_id}")))?;
        push_reference_spec(
            &mut specs,
            &mut seen,
            limit,
            asset_id,
            "reference".into(),
            "参考图".into(),
        );
    }

    if input_bool_or(&job.input, "include_character_cards", true) {
        if let Some(characters) = characters {
            let include_project_settings =
                input_bool_or(&job.input, "include_project_settings", true);
            let creative = if include_project_settings {
                project_creative_for_job(job, projects)?
            } else {
                None
            };
            let mut ids = creative
                .map(|creative| creative.character_ids)
                .unwrap_or_default();
            ids.extend(input_character_ids(&job.input));
            let mut card_seen = std::collections::HashSet::new();
            for id in ids {
                if specs.len() >= limit {
                    break;
                }
                if !card_seen.insert(id) {
                    continue;
                }
                if let Ok(card) = characters.get(id) {
                    for asset_id in &card.turnaround_asset_ids {
                        push_reference_spec(
                            &mut specs,
                            &mut seen,
                            limit,
                            *asset_id,
                            "character_turnaround".into(),
                            format!("{}三视图", card.name),
                        );
                    }
                    for asset_id in &card.ref_asset_ids {
                        push_reference_spec(
                            &mut specs,
                            &mut seen,
                            limit,
                            *asset_id,
                            "character_reference".into(),
                            format!("{}参考", card.name),
                        );
                    }
                }
            }
        }
    }

    Ok(specs
        .into_iter()
        .enumerate()
        .map(|(index, (asset_id, role, description))| ReferenceSpec {
            asset_id,
            role,
            label: format!("图{}", index + 1),
            description,
        })
        .collect())
}

fn reference_prompt_entries(specs: &[ReferenceSpec]) -> Vec<PromptReference> {
    specs
        .iter()
        .map(|spec| PromptReference {
            label: spec.label.clone(),
            role: spec.role.clone(),
            description: spec.description.clone(),
        })
        .collect()
}

/// 抽取用户本次在作业里填写的原始画面要求（不含工程设定、风格卡、角色卡等系统注入），
/// 供豆包式提示词优化逐点核对，避免优化后丢掉用户明说的主体、动作、颜色、场景和限制。
fn build_visual_brief_prompt(image: &VisualRefineImage, user_request: &str) -> String {
    let is_base = matches!(image.role.as_str(), "base" | "edit_base");
    let target = if is_base {
        "待编辑底图（本次要被修改的原图）".to_string()
    } else {
        format!("{}（{}：{}）", image.label, image.role, image.description)
    };
    let request = user_request.trim();
    let request_section = if request.is_empty() {
        "\n请先判断画面内容与可能用途，按主体/人物、环境、画面、文字四部分尽量详细记录。\n"
            .to_string()
    } else if is_base {
        format!(
            "\n本次用户希望修改：{request}\n请先判断用户意图与最看重的侧重点，再优先、准确且详细地描述与这次修改和侧重点直接相关的可见对象、属性、材质、纹理、结构与周围环境；同时保留主体/人物、环境、画面三段基本信息。只描述现状，不要按用户要求虚构修改后的结果。\n"
        )
    } else {
        format!(
            "\n本次用户要求：{request}\n请先判断用户意图与最看重的侧重点，再优先、准确且详细地描述与本次要求和侧重点直接相关的可见外观、材质、结构、场景或风格特征；同时保留主体/人物、环境、画面三段基本信息。只描述现状，不要按用户要求虚构修改后的结果。\n"
        )
    };
    format!(
        "你是图像内容观察员。请先根据用户输入判断用户意图与侧重点，再查看这张{target}，用中文客观、尽量详细地记录图中实际可见的内容，供后续素材描述与提示词优化参考。\n\
         只写图中确实能看到的信息：不得猜测人物身份、剧情、品牌或镜头外内容；不要评价质量，不要输出标题、Markdown、JSON 或“图片里/这张图”等套话。\n\
         必须覆盖：\n\
         1. 主体：数量；每个角色的年龄阶段与年龄感（必须明确写出，如幼儿/儿童/少年/青年/中年/老年，用面部成熟度、脸部轮廓、皮肤纹理等可见线索判断，不猜测精确岁数）、脸型与可观察的五官/眉眼特征、肤色、发型/发色、服装款式/材质/纹理/配饰、姿势、朝向、表情、在画面中的位置和大小；\n\
         2. 年龄一致性要点：如实记录所有可见人物的年龄阶段，不得把儿童写成成年人、把老人写成年轻人，也不得隐瞒或改写明显年龄特征；\n\
         3. 环境：前景、背景、地面、天空、主要道具及其材质、颜色、空间层次与位置关系；\n\
         4. 画面：构图/景别/机位视角、光线方向与色调、明暗层次、材质/画风；\n\
         5. 文字：如有清晰可辨认文字请如实抄录，没有则不要写文字或水印。\n\
         详略要求：与用户意图和侧重点直接相关的部分（例如要修改的对象、要保留的人物脸部与年龄、要更换的服装/背景、要融合的参考元素）要尽可能详细，写清形状结构、材质纹理、颜色层次、光影和位置关系；其他部分保留基本事实即可。{request_section}\
         建议约 300–600 个汉字，重点较多时可写到约 1200 个汉字；用分号或短句分隔紧凑描述；只描述画面，不重复用户要求里的修改指令。"
    )
}

fn clean_visual_brief_text(raw: &str) -> String {
    let mut text = raw.trim();
    if let Some(rest) = text.strip_prefix("```") {
        let body = rest.split_once('\n').map(|(_, body)| body).unwrap_or(rest);
        text = body
            .rsplit_once("```")
            .map(|(body, _)| body)
            .unwrap_or(body);
    }
    text.trim()
        .chars()
        .take(MAX_VISUAL_REFINE_BRIEF_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

fn media_user_request(job: &Job) -> String {
    let prompt = input_string(&job.input, "prompt");
    let mut parts = Vec::new();
    if !prompt.is_empty() {
        parts.push(prompt.clone());
    }
    for (key, label) in [
        ("action", "动作"),
        ("location", "场景"),
        ("lighting", "光线"),
        ("camera", "镜头"),
        ("mood", "氛围"),
        ("style", "风格"),
        ("shot_id", "镜号"),
        ("scene_id", "场次"),
        ("shot_size", "景别"),
        ("camera_move", "运镜"),
        ("emotion", "情绪"),
        ("transition", "转场"),
        ("shot_context", "构图与站位"),
    ] {
        let value = input_string(&job.input, key);
        if !value.is_empty() && !prompt.contains(&value) {
            parts.push(format!("{label}：{value}"));
        }
    }
    match job.input.get("dialogue") {
        Some(Value::Array(items)) => {
            let lines: Vec<String> = items
                .iter()
                .filter_map(|item| {
                    let text = item
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|text| !text.is_empty())?;
                    let speaker = item
                        .get("speaker")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|speaker| !speaker.is_empty());
                    Some(match speaker {
                        Some(speaker) => format!("{speaker}：{text}"),
                        None => text.to_string(),
                    })
                })
                .collect();
            if !lines.is_empty() && !prompt.contains(&lines.join("；")) {
                parts.push(format!("台词：{}", lines.join("；")));
            }
        }
        Some(Value::String(text)) if !text.trim().is_empty() && !prompt.contains(text.trim()) => {
            parts.push(format!("台词：{}", text.trim()));
        }
        _ => {}
    }
    let description = input_string(&job.input, "description");
    if !description.is_empty() && description != prompt {
        parts.push(format!("补充描述：{description}"));
    }
    if input_bool_or(&job.input, "post_tts", false) {
        parts.push("台词后配音：画面人物不开口，只保留环境声与音效，不生成对白和口型".into());
    }
    parts.join("\n")
}

async fn prompt_from_project_job(
    job: &Job,
    projects: Option<&dyn ProjectRepo>,
    characters: Option<&CharacterService>,
    cards: Option<&ResourceCardService>,
    reference_limit: usize,
    dialect: PromptDialect,
) -> Result<(String, String), ExecutorError> {
    if job.input.get("redraw_card").is_some() {
        let prompt = input_string(&job.input, "prompt");
        if prompt.trim().is_empty() {
            return Err(ExecutorError::Failed("卡片重绘作业缺少提示词".into()));
        }
        return Ok((prompt, input_string_list(&job.input, "negative").join(", ")));
    }
    let is_image_edit = has_image_edit_base(job);
    let include_project_settings =
        input_bool_or(&job.input, "include_project_settings", !is_image_edit);
    let include_style_card = input_bool_or(&job.input, "include_style_card", !is_image_edit);
    let include_character_cards =
        input_bool_or(&job.input, "include_character_cards", !is_image_edit);
    let mut request = if let Some(raw) = job.input.get("prompt_request") {
        serde_json::from_value::<PromptRequest>(raw.clone())
            .map_err(|error| ExecutorError::Failed(format!("prompt_request 不合法: {error}")))?
    } else {
        let subject = job
            .input
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                ExecutorError::Failed("作业输入缺少非空 prompt 或 prompt_request".into())
            })?;
        PromptRequest {
            provider: PromptProvider::Generic,
            language: if dialect == PromptDialect::DiffusionTags {
                PromptLanguage::En
            } else {
                PromptLanguage::Zh
            },
            subject: subject.to_string(),
            action: input_string(&job.input, "action"),
            camera: input_string(&job.input, "camera"),
            lighting: input_string(&job.input, "lighting"),
            mood: input_string(&job.input, "mood"),
            location: input_string(&job.input, "location"),
            style: input_string(&job.input, "style"),
            shot_id: input_string(&job.input, "shot_id"),
            episode: job
                .input
                .get("episode")
                .and_then(Value::as_u64)
                .map(|v| v as u32),
            scene_id: input_string(&job.input, "scene_id"),
            shot_size: input_string(&job.input, "shot_size"),
            camera_move: input_string(&job.input, "camera_move"),
            emotion: input_string(&job.input, "emotion"),
            transition: input_string(&job.input, "transition"),
            shot_context: input_string(&job.input, "shot_context"),
            references: Vec::new(),
            characters: Vec::new(),
            dialogue: Vec::new(),
            negative: input_string_list(&job.input, "negative"),
            duration_ms: job
                .input
                .get("duration_ms")
                .and_then(Value::as_u64)
                .or_else(|| {
                    job.input
                        .get("duration_s")
                        .and_then(Value::as_f64)
                        .map(|seconds| (seconds * 1000.0).round().max(1.0) as u64)
                }),
            aspect_ratio: input_string(&job.input, "aspect_ratio"),
            post_tts: input_bool_or(&job.input, "post_tts", false),
            max_chars: job
                .input
                .get("max_chars")
                .and_then(Value::as_u64)
                .map(|value| value as usize),
            project: None,
        }
    };

    if job.input.get("post_tts").is_some() {
        request.post_tts = input_bool_or(&job.input, "post_tts", request.post_tts);
    }
    let creative = if include_project_settings {
        project_creative_for_job(job, projects)?
    } else {
        None
    };
    if let Some(creative) = creative.as_ref() {
        request.project = Some(creative.clone());
        if request.aspect_ratio.trim().is_empty() {
            request.aspect_ratio = creative.aspect_ratio.clone();
        }
        if request.negative.is_empty() && !creative.negative.trim().is_empty() {
            request.negative.push(creative.negative.clone());
        }
    }

    if include_style_card {
        let style_id = {
            let from_input = input_string(&job.input, "style_id");
            if !from_input.is_empty() {
                Some(from_input)
            } else {
                creative
                    .as_ref()
                    .map(|creative| creative.visual_style_id.trim().to_string())
                    .filter(|id| !id.is_empty())
            }
        };
        if let (Some(cards), Some(style_id)) = (cards, style_id) {
            if let Some((card, _)) = cards
                .get_style(&style_id)
                .map_err(|error| ExecutorError::Failed(format!("读取风格卡失败: {error}")))?
            {
                let card_prompt =
                    if job.kind == JobKind::Video && !card.video_prompt.trim().is_empty() {
                        card.video_prompt.trim()
                    } else if !card.image_prompt.trim().is_empty() {
                        card.image_prompt.trim()
                    } else {
                        card.video_prompt.trim()
                    };
                if !card_prompt.is_empty() {
                    request.style = append_clause(&request.style, card_prompt);
                }
                if !card.negative.trim().is_empty() {
                    request.negative.push(card.negative.clone());
                }
            }
        }
    }

    let references = collect_job_references(job, projects, characters, reference_limit)?;
    let reference_by_asset: std::collections::HashMap<AssetId, String> = references
        .iter()
        .map(|spec| (spec.asset_id, spec.label.clone()))
        .collect();
    if !references.is_empty() {
        request.references = reference_prompt_entries(&references);
    } else if request.references.is_empty() {
        // 首尾帧等无参考图模式：保留 prompt_request 自带说明（若有）。
    }

    if include_character_cards {
        let mut ids = creative
            .as_ref()
            .map(|creative| creative.character_ids.clone())
            .unwrap_or_default();
        ids.extend(input_character_ids(&job.input));
        let mut seen = std::collections::HashSet::new();
        if let Some(characters) = characters {
            for id in ids {
                if !seen.insert(id) {
                    continue;
                }
                if let Ok(card) = characters.get(id) {
                    if !request.characters.iter().any(|item| item.name == card.name) {
                        let mut labels = Vec::new();
                        for asset_id in card
                            .turnaround_asset_ids
                            .iter()
                            .chain(card.ref_asset_ids.iter())
                        {
                            if let Some(label) = reference_by_asset.get(asset_id) {
                                if !labels.contains(label) {
                                    labels.push(label.clone());
                                }
                            }
                        }
                        request.characters.push(PromptCharacter {
                            name: card.name,
                            appearance: card.appearance,
                            wardrobe: card.wardrobe,
                            consistency: card.consistency,
                            negative: card.negative,
                            reference_labels: labels,
                            turnaround_asset_ids: card.turnaround_asset_ids,
                        });
                    }
                }
            }
        }
    }

    let plan = compile(&request)
        .map_err(|error| ExecutorError::Failed(format!("提示词编译失败: {error}")))?;
    if !is_image_edit {
        return Ok((plan.positive, plan.negative));
    }
    // 图生图/图片改写：编辑要求必须放最前面，底图/参考图分工紧随其后；
    // 工程设定/风格卡默认不注入，只有用户显式 include_* 才作为补充，避免覆盖用户要改的内容。
    let edit_request = {
        let text = media_user_request(job);
        if text.trim().is_empty() {
            request.subject.trim().to_string()
        } else {
            text
        }
    };
    let include_supplement =
        include_project_settings || include_style_card || include_character_cards;
    let section_text = |key: sdw_domain::prompt::PromptSectionKey| {
        plan.sections
            .iter()
            .find(|section| section.key == key)
            .map(|section| section.text.trim().to_string())
            .filter(|text| !text.is_empty())
    };
    if dialect == PromptDialect::DiffusionTags {
        // 本地扩散模型不懂中文编辑模板/“图1是底图/不要重绘”等元指令：
        // 确定性草稿只保留编辑要求本身与可翻译的补充设定 + 英文画质后缀，
        // 交给优化器改写成英文目标画面描述；关闭 AI 优化时也不会污染中文脚手架。
        let mut parts = Vec::new();
        if !edit_request.trim().is_empty() {
            parts.push(edit_request.trim().to_string());
        }
        let mut supplements = Vec::new();
        if include_supplement {
            for key in [
                sdw_domain::prompt::PromptSectionKey::Style,
                sdw_domain::prompt::PromptSectionKey::Lighting,
                sdw_domain::prompt::PromptSectionKey::Mood,
                sdw_domain::prompt::PromptSectionKey::Location,
                sdw_domain::prompt::PromptSectionKey::Scene,
                sdw_domain::prompt::PromptSectionKey::Characters,
                sdw_domain::prompt::PromptSectionKey::Constraints,
            ] {
                if let Some(text) = section_text(key) {
                    supplements.push(text);
                }
            }
        }
        if !supplements.is_empty() {
            parts.push(format!(
                "Style and setting details (must not override edit request): {}",
                supplements.join("; ")
            ));
        }
        if let Some(quality) = section_text(sdw_domain::prompt::PromptSectionKey::Quality) {
            parts.push(quality);
        }
        return Ok((parts.join("\n"), plan.negative));
    }
    let mut parts = vec![format!("图1是待编辑底图。编辑要求：{edit_request}")];
    if let Some(references) = section_text(sdw_domain::prompt::PromptSectionKey::References) {
        parts.push(references);
    }
    if include_supplement {
        let mut supplements = Vec::new();
        for key in [
            sdw_domain::prompt::PromptSectionKey::Style,
            sdw_domain::prompt::PromptSectionKey::Lighting,
            sdw_domain::prompt::PromptSectionKey::Mood,
            sdw_domain::prompt::PromptSectionKey::Location,
            sdw_domain::prompt::PromptSectionKey::Scene,
            sdw_domain::prompt::PromptSectionKey::Characters,
            sdw_domain::prompt::PromptSectionKey::Constraints,
        ] {
            if let Some(text) = section_text(key) {
                supplements.push(text);
            }
        }
        if !supplements.is_empty() {
            parts.push(format!(
                "风格与设定补充（不得覆盖编辑要求）：{}",
                supplements.join("；")
            ));
        }
    }
    if let Some(parameters) = section_text(sdw_domain::prompt::PromptSectionKey::Parameters) {
        parts.push(parameters);
    }
    if let Some(quality) = section_text(sdw_domain::prompt::PromptSectionKey::Quality) {
        parts.push(quality);
    }
    parts.push(IMAGE_EDIT_INSTRUCTION.into());
    if has_non_empty_str(&job.input, "mask_asset_id") {
        parts.push(IMAGE_EDIT_MASK_INSTRUCTION.into());
    }
    Ok((parts.join("\n"), plan.negative))
}

/// 按实际路由的模型 skill 与供应商调用能力注入提示词：
/// - 有独立 negative 字段（百炼 qwen-image / ComfyUI / H3）就走字段；
/// - 没有独立字段（方舟 / MiniMax / OpenAI-compatible）就自动内联“避免：...”，
///   并去掉已经在正向正文里出现的重复词；
/// - 不支持 negative 的模型（FLUX.2）不发送 negative，改用 skill 的正向守卫描述。
fn inject_route_prompt(
    job: &Job,
    route: &ModelRoute,
    prompt: &str,
    negative: &str,
    text_guard: bool,
) -> InjectedRoutePrompt {
    let target = prompt_target_for_route(job, route);
    let skill = select_prompt_skill(Some(&target));
    let dialect = skill
        .map(PromptSkill::prompt_dialect)
        .unwrap_or(PromptDialect::Natural);
    let mode = effective_negative_mode(skill, route);
    let max_chars = skill.map(PromptSkill::negative_max_chars).unwrap_or(0);
    let base_negative = if dialect == PromptDialect::DiffusionTags {
        strip_cjk_negative_terms(negative)
    } else {
        negative.to_string()
    };
    let route_negative = if matches!(mode, NegativePromptMode::Inline) && has_image_edit_base(job) {
        remove_negative_terms(&base_negative, IMAGE_EDIT_ABSTRACT_NEGATIVE_TERMS)
    } else {
        base_negative
    };
    let clipped_negative = clip_negative_text(&route_negative, max_chars);
    let mut prompt_out = prompt.trim().to_string();
    let mut positive_guard_applied = false;
    let effective_negative = match mode {
        NegativePromptMode::Omit => {
            if let Some(guard) = skill
                .map(PromptSkill::positive_guard)
                .filter(|guard| !guard.is_empty())
            {
                if !prompt_out.contains(guard) {
                    prompt_out = if prompt_out.is_empty() {
                        guard.to_string()
                    } else {
                        format!("{prompt_out}\n{guard}")
                    };
                    positive_guard_applied = true;
                }
            }
            String::new()
        }
        NegativePromptMode::Separate => clipped_negative,
        NegativePromptMode::Inline => {
            prompt_out = append_inline_negative(&prompt_out, &clipped_negative);
            clipped_negative
        }
    };
    let info = json!({
        "mode": "deterministic",
        "skill_id": skill.map(|item| item.id.as_str()),
        "dialect": dialect.as_str(),
        "negative_mode": mode.as_str(),
        "negative_max_chars": max_chars,
        "negative_chars": effective_negative.chars().count(),
        "text_guard": text_guard,
        "positive_guard_applied": positive_guard_applied,
        "prompt_changed": prompt_out.trim() != prompt.trim(),
        "prompt_chars": prompt_out.chars().count(),
    });
    InjectedRoutePrompt {
        prompt: prompt_out,
        negative: effective_negative,
        info,
    }
}

fn effective_negative_mode(skill: Option<&PromptSkill>, route: &ModelRoute) -> NegativePromptMode {
    let native_supported = provider_supports_separate_negative(route);
    match skill.and_then(PromptSkill::negative_prompt_mode) {
        Some(NegativePromptMode::Omit) => NegativePromptMode::Omit,
        Some(NegativePromptMode::Separate) if native_supported => NegativePromptMode::Separate,
        Some(NegativePromptMode::Inline) => NegativePromptMode::Inline,
        // skill 期望独立字段但当前调用渠道没有该参数时，退回内联追加，不能静默丢负向词。
        Some(NegativePromptMode::Separate) | None => {
            if native_supported {
                NegativePromptMode::Separate
            } else {
                NegativePromptMode::Inline
            }
        }
    }
}

fn provider_supports_separate_negative(route: &ModelRoute) -> bool {
    let provider = route.provider.to_ascii_lowercase();
    let model = route.model.to_ascii_lowercase();
    matches!(provider.as_str(), "comfyui" | "comfy_local" | "h3_local")
        || (provider == "bailian" && (model.contains("qwen-image") || model.contains("qwen_image")))
}

fn remove_negative_terms(existing: &str, remove: &[&str]) -> String {
    existing
        .split([',', '，', '\n'])
        .map(str::trim)
        .filter(|term| !term.is_empty())
        .filter(|term| {
            let lower = term.to_lowercase();
            !remove.iter().any(|blocked| blocked.to_lowercase() == lower)
        })
        .collect::<Vec<_>>()
        .join("，")
}

/// 本地扩散模型的 negative 只保留英文词条；项目设定/风格卡里继承的中文负向词
/// 不会被 SD CLIP 理解，还会稀释 token 权重。
fn strip_cjk_negative_terms(value: &str) -> String {
    value
        .split([',', '，', '\n'])
        .map(str::trim)
        .filter(|term| !term.is_empty() && !prompt_contains_cjk(term))
        .collect::<Vec<_>>()
        .join(", ")
}

fn clip_negative_text(value: &str, max_chars: usize) -> String {
    let value = value.trim();
    if max_chars == 0 || value.chars().count() <= max_chars {
        return value.to_string();
    }
    let mut out: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn append_inline_negative(prompt: &str, negative: &str) -> String {
    let prompt = prompt.trim();
    let negative = negative.trim();
    if negative.is_empty() {
        return prompt.to_string();
    }
    let lower_prompt = prompt.to_lowercase();
    let missing: Vec<&str> = negative
        .split([',', '，', '\n'])
        .map(str::trim)
        .filter(|term| !term.is_empty())
        .filter(|term| !lower_prompt.contains(&term.to_lowercase()))
        .collect();
    if missing.is_empty() {
        return prompt.to_string();
    }
    let clause = missing.join("，");
    if prompt.is_empty() {
        format!("避免：{clause}")
    } else {
        format!("{prompt}\n避免：{clause}")
    }
}

/// 用户是否明确要求在画面里生成可读文字（字幕/标题/招牌字/海报字等）。
/// 只有明确要求时才跳过自动文字守卫；带“不要/禁止/避免/无/不含”等否定词的子句不算要求。
fn job_requests_visible_text(job: &Job) -> bool {
    fn collect(value: &Value, key: Option<&str>, out: &mut Vec<String>) {
        if key.is_some_and(|key| {
            matches!(
                key,
                "negative"
                    | "negative_prompt"
                    | "dialogue"
                    | "characters"
                    | "provider"
                    | "model"
                    | "source"
                    | "job_id"
                    | "prompt_session_id"
                    | "revision_asset_id"
            )
        }) {
            return;
        }
        match value {
            Value::String(text) => {
                let text = text.trim();
                if !text.is_empty() {
                    out.push(text.to_string());
                }
            }
            Value::Array(items) => {
                for item in items {
                    collect(item, key, out);
                }
            }
            Value::Object(map) => {
                for (child_key, child) in map {
                    collect(child, Some(child_key), out);
                }
            }
            _ => {}
        }
    }

    let mut texts = Vec::new();
    collect(&job.input, None, &mut texts);
    const TERMS: &[&str] = &[
        "文字",
        "大字",
        "字样",
        "写字",
        "字幕",
        "标题",
        "标语",
        "字卡",
        "招牌字",
        "海报字",
        "手写",
        "字体",
        "text",
        "typography",
        "lettering",
        "caption",
        "logo",
        "标志",
        "水印",
    ];
    const NEGATIONS: &[&str] = &[
        "不要", "禁止", "避免", "不含", "没有", "无", "去除", "去掉", "移除", "no ", "without",
        "avoid", "not ",
    ];
    for text in texts {
        for line in text.lines() {
            // 正向正文里可能已经带了系统的“避免：...”段（例如风格卡 frame_prompt 或
            // 工程约束注入），负向段里的“文字/水印”不能被误判成用户要求画内文字。
            let visible = line
                .split("避免：")
                .next()
                .unwrap_or(line)
                .split("avoid:")
                .next()
                .unwrap_or(line);
            for clause in
                visible.split(['，', ',', '。', '.', '；', ';', '|', '！', '!', '？', '?'])
            {
                let clause = clause.trim();
                if clause.is_empty() {
                    continue;
                }
                let lower = clause.to_lowercase();
                for term in TERMS {
                    let term_lower = term.to_lowercase();
                    let Some(index) = find_term(&lower, &term_lower, term.is_ascii()) else {
                        continue;
                    };
                    let before = &lower[..index];
                    if NEGATIONS.iter().any(|negation| before.contains(negation)) {
                        continue;
                    }
                    return true;
                }
            }
        }
    }
    false
}

/// ASCII 词按词边界匹配，避免 `context` 命中 `text`；中文按子串匹配。
fn find_term(text: &str, term: &str, ascii_word: bool) -> Option<usize> {
    if !ascii_word || term.is_empty() {
        return text.find(term);
    }
    let bytes = text.as_bytes();
    let mut from = 0usize;
    while let Some(offset) = text[from..].find(term) {
        let index = from + offset;
        let end = index + term.len();
        let prev_ok = index == 0 || !bytes[index - 1].is_ascii_alphanumeric();
        let next_ok = end >= bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if prev_ok && next_ok {
            return Some(index);
        }
        from = index + term.len();
    }
    None
}

fn append_clause(existing: &str, addition: &str) -> String {
    let existing = existing.trim();
    let addition = addition.trim();
    if existing.is_empty() {
        addition.to_string()
    } else if addition.is_empty() {
        existing.to_string()
    } else {
        format!("{existing}；{addition}")
    }
}

fn usage_json(usage: crate::ports::UsageStats) -> Value {
    json!({
        "prompt_tokens": usage.prompt_tokens,
        "completion_tokens": usage.completion_tokens,
        "media_seconds": usage.media_seconds,
        "characters": usage.characters
    })
}

fn merge_usage(total: &mut UsageStats, usage: UsageStats) {
    total.prompt_tokens += usage.prompt_tokens;
    total.completion_tokens += usage.completion_tokens;
    total.media_seconds += usage.media_seconds;
    total.characters += usage.characters;
}

fn parse_review_frame(time_s: Option<f64>, text: &str) -> Result<Value, ExecutorError> {
    let fallback_summary = format!(
        "模型未返回可解析的结构化检查结果：{}",
        short_review_text(text, 180)
    );
    let Some(payload) = extract_json_object(text) else {
        return Ok(json!({
            "time_s": time_s,
            "verdict": "needs_attention",
            "summary": fallback_summary,
            "issues": []
        }));
    };

    let mut issues = payload
        .get("issues")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(time_s) = time_s {
        for issue in &mut issues {
            if let Some(object) = issue.as_object_mut() {
                object.entry("time_s").or_insert_with(|| json!(time_s));
            }
        }
    }
    let raw_verdict = payload
        .get("verdict")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let parsed_pass = matches!(
        raw_verdict.as_str(),
        "pass" | "passed" | "ok" | "approved" | "reasonable"
    );
    let verdict = if parsed_pass && issues.is_empty() {
        "passed"
    } else {
        "needs_attention"
    };
    let default_summary = if verdict == "passed" {
        "未发现明显问题"
    } else if issues.is_empty() {
        "模型未给出明确结论，请人工确认"
    } else {
        "发现需要人工关注的内容"
    };
    let summary = payload
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| short_review_text(value, 240))
        .unwrap_or_else(|| default_summary.to_string());
    Ok(json!({
        "time_s": time_s,
        "verdict": verdict,
        "summary": summary,
        "issues": issues
    }))
}

fn extract_json_object(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end < start {
        return None;
    }
    serde_json::from_str(&text[start..=end]).ok()
}

fn short_review_text(value: &str, max_chars: usize) -> String {
    let value = value.trim();
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    let mut out: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn media_invocation_options(
    base: &Value,
    route_options: &Value,
    provider: &str,
    index: u64,
    invocations: u64,
    job_id: sdw_domain::ids::JobId,
) -> Value {
    let mut options = base.clone();
    let Some(map) = options.as_object_mut() else {
        return options;
    };
    if invocations > 1 {
        let fallback_job_id = job_id.to_string();
        let base_job_id = map
            .get("job_id")
            .and_then(Value::as_str)
            .unwrap_or(&fallback_job_id);
        map.insert(
            "job_id".into(),
            json!(format!("{base_job_id}-{}", index + 1)),
        );
    }
    let base_seed = map
        .get("seed")
        .and_then(Value::as_u64)
        .or_else(|| route_options.get("seed").and_then(Value::as_u64));
    let local_comfy =
        provider.eq_ignore_ascii_case("comfyui") || provider.eq_ignore_ascii_case("comfy_local");
    let seed = base_seed.or_else(|| local_comfy.then(fresh_media_seed));
    if let Some(seed) = seed {
        map.insert("seed".into(), json!(seed.saturating_add(index)));
    }
    options
}

/// ComfyUI 未显式传 seed 时会自行选种；执行器提前生成并写进请求，
/// 让任务详情记录的值与真正提交给工作流的值完全一致。
fn fresh_media_seed() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    nanos ^ COUNTER.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed)
}

fn prompt_session_id(job: &Job, create: bool) -> Option<AgentSessionId> {
    job.input
        .get("prompt_session_id")
        .and_then(Value::as_str)
        .and_then(|raw| raw.trim().parse().ok())
        .or_else(|| create.then(AgentSessionId::new))
}

fn media_execution_metadata(
    job: &Job,
    route: &ModelRoute,
    media: MediaCostInput,
    batch: &MediaBatchResult,
    refine_info: Option<&Value>,
    final_prompt_chars: usize,
    injection_info: Option<&Value>,
) -> Value {
    let first_options = batch
        .calls
        .first()
        .map(|call| &call.options)
        .unwrap_or(&Value::Null);
    let seeds: Vec<u64> = batch
        .calls
        .iter()
        .filter_map(|call| call.options.get("seed").and_then(Value::as_u64))
        .collect();
    let first_seed = seeds.first().copied();

    let mut parameters = serde_json::Map::new();
    for (key, value) in route.options.as_object().into_iter().flatten() {
        if !execution_parameter_hidden(key) && safe_execution_value(value) {
            parameters.insert(key.clone(), value.clone());
        }
    }
    if let Some(input) = job.input.as_object() {
        for (key, value) in input {
            if execution_input_hidden(key) || !safe_execution_value(value) {
                continue;
            }
            parameters.insert(key.clone(), value.clone());
        }
    }
    if let Some(options) = first_options.as_object() {
        for (key, value) in options {
            if !execution_parameter_hidden(key) && safe_execution_value(value) {
                parameters.insert(key.clone(), value.clone());
            }
        }
    }
    let target = prompt_target_for_route(job, route);
    let skill = select_prompt_skill(Some(&target));
    let refine_used = refine_info
        .and_then(|info| info.get("rounds"))
        .and_then(Value::as_u64)
        .is_some_and(|rounds| rounds > 0);
    let deterministic_injected = injection_info
        .and_then(|info| info.get("prompt_changed"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || injection_info
            .and_then(|info| info.get("text_guard"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
        || injection_info
            .and_then(|info| info.get("negative_mode"))
            .and_then(Value::as_str)
            .is_some_and(|mode| mode != "omit");
    let skill_json = json!({
        "id": refine_info
            .and_then(|info| info.get("skill_id"))
            .and_then(Value::as_str)
            .or_else(|| skill.map(|item| item.id.as_str())),
        "title": refine_info
            .and_then(|info| info.get("skill_title"))
            .and_then(Value::as_str)
            .or_else(|| skill.map(|item| item.title.as_str())),
        "source_kind": refine_info
            .and_then(|info| info.get("skill_source_kind"))
            .and_then(Value::as_str)
            .or_else(|| skill.map(|item| item.source_kind.as_str())),
        "source_url": refine_info
            .and_then(|info| info.get("skill_source_url"))
            .and_then(Value::as_str)
            .or_else(|| {
                skill
                    .and_then(|item| item.source_urls.first())
                    .map(String::as_str)
            }),
        // 没有经过 AI 优化时，提示词使用确定性四段拼装；不要把“选中的 skill”
        // 误报成“已经按 skill 改写”。自动注入情况单列在 auto_injected / injection。
        "applied_to_prompt": refine_used,
        "auto_injected": deterministic_injected,
        "negative_mode": injection_info
            .and_then(|info| info.get("negative_mode"))
            .and_then(Value::as_str),
        "dialect": refine_info
            .and_then(|info| info.get("dialect"))
            .and_then(Value::as_str)
            .or_else(|| skill.map(|item| item.prompt_dialect().as_str())),
        "profile_id": refine_info
            .and_then(|info| info.get("profile_id"))
            .and_then(Value::as_str)
            .or_else(|| {
                select_model_prompt_profile(Some(&target)).map(|profile| profile.id.as_str())
            }),
        "profile_title": refine_info
            .and_then(|info| info.get("profile_title"))
            .and_then(Value::as_str)
            .or_else(|| {
                select_model_prompt_profile(Some(&target)).map(|profile| profile.title.as_str())
            }),
        "profile_template": select_model_prompt_profile(Some(&target))
            .map(|profile| profile.template.trim()),
        "recommended_max_chars": skill.map(|item| item.recommended_max_chars),
        "assembly": if refine_used { "ai_optimized" } else { "four_part" },
    });
    let original_prompt = job
        .input
        .get("prompt")
        .and_then(Value::as_str)
        .or_else(|| job.input.get("description").and_then(Value::as_str))
        .unwrap_or_default();
    let session_id = refine_info
        .and_then(|info| info.get("session_id"))
        .and_then(Value::as_str)
        .or_else(|| job.input.get("prompt_session_id").and_then(Value::as_str));
    let first_frame_asset_id = job
        .input
        .get("first_frame_asset_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let last_frame_asset_id = job
        .input
        .get("last_frame_asset_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let edit_asset_id = image_edit_base_id(&job.input);
    let mask_asset_id = job
        .input
        .get("mask_asset_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let reference_images: Vec<Value> = first_options
        .get("reference_images")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    json!({
                        "asset_id": item.get("asset_id").cloned().unwrap_or(Value::Null),
                        "label": item.get("label").cloned().unwrap_or(Value::Null),
                        "role": item.get("role").cloned().unwrap_or(Value::Null),
                        "description": item.get("description").cloned().unwrap_or(Value::Null),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    json!({
        "provider": route.provider,
        "model": route.model,
        "operation": if batch.edited { "edit" } else { "generate" },
        "width": media.width,
        "height": media.height,
        "fps": media.fps,
        "duration_s": media.duration_s,
        "count": batch.invocations,
        "seed": first_seed,
        "seeds": seeds,
        "parameters": Value::Object(parameters),
        "references": {
            "first_frame_asset_id": first_frame_asset_id,
            "last_frame_asset_id": last_frame_asset_id,
            "base_asset_id": edit_asset_id,
            "mask_asset_id": mask_asset_id,
            "reference_images": reference_images,
        },
        "prompt": {
            "session_id": session_id,
            "original_chars": original_prompt.chars().count(),
            "final_chars": final_prompt_chars,
            "skill": skill_json,
            "injection": injection_info.cloned().unwrap_or(Value::Null),
            "refine": refine_info.cloned().unwrap_or(Value::Null),
        },
    })
}

fn generated_asset_labels(
    job_id: sdw_domain::ids::JobId,
    route: &ModelRoute,
    media: MediaCostInput,
    edited: bool,
    options: &Value,
    mime: &str,
) -> Vec<(String, String)> {
    let mut labels = vec![
        ("origin".to_string(), "generated".to_string()),
        ("provider".to_string(), route.provider.clone()),
        ("model".to_string(), route.model.clone()),
        (
            "operation".to_string(),
            if edited { "edit" } else { "generate" }.to_string(),
        ),
        ("job_id".to_string(), job_id.to_string()),
        ("mime".to_string(), mime.to_string()),
    ];
    let push_number = |labels: &mut Vec<(String, String)>, key: &str, value: u64| {
        labels.push((key.to_string(), value.to_string()));
    };

    match media.kind {
        JobKind::Image => {
            push_number(&mut labels, "width", u64::from(media.width));
            push_number(&mut labels, "height", u64::from(media.height));
        }
        JobKind::Video => {
            push_number(&mut labels, "width", u64::from(media.width));
            push_number(&mut labels, "height", u64::from(media.height));
            push_number(&mut labels, "fps", u64::from(media.fps));
            labels.push(("duration_s".to_string(), media.duration_s.to_string()));
        }
        JobKind::Audio if media.duration_s > 0.0 => {
            labels.push(("duration_s".to_string(), media.duration_s.to_string()));
        }
        _ => {}
    }
    if media.count > 1 {
        push_number(&mut labels, "count", media.count);
    }

    if let Some(seed) = options
        .get("seed")
        .or_else(|| route.options.get("seed"))
        .and_then(scalar_label_value)
    {
        labels.push(("seed".to_string(), seed));
    }

    for (input_key, label_key) in [
        ("first_frame_asset_id", "reference_first_frame"),
        ("last_frame_asset_id", "reference_last_frame"),
        ("asset_id", "reference_base"),
        ("mask_asset_id", "reference_mask"),
    ] {
        if let Some(value) = options
            .get(input_key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            labels.push((label_key.to_string(), value.to_string()));
        }
    }

    let mut parameters = std::collections::BTreeMap::new();
    for source in [&route.options, options] {
        for key in [
            "steps",
            "cfg",
            "sampler",
            "sampler_name",
            "scheduler",
            "shift",
            "denoise",
            "resolution",
            "ratio",
            "duration",
            "generate_audio",
            "output_format",
            "style_id",
            "aspect_ratio",
            "voice",
            "format",
            "mode",
            "call_method",
            "lora_name",
            "lora_strength",
        ] {
            if let Some(value) = source.get(key).and_then(scalar_label_value) {
                parameters.insert(key, value);
            }
        }
    }
    labels.extend(
        parameters
            .into_iter()
            .map(|(key, value)| (key.to_string(), value)),
    );
    labels.retain(|(key, value)| !key.trim().is_empty() && !value.trim().is_empty());
    labels
}

fn scalar_label_value(value: &Value) -> Option<String> {
    let raw = match value {
        Value::String(text) => {
            let text = text.trim();
            if text.is_empty() || text.starts_with("data:") {
                return None;
            }
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        }
        Value::Number(number) => number.to_string(),
        Value::Bool(value) => value.to_string(),
        _ => return None,
    };
    let mut text: String = raw.chars().take(160).collect();
    if raw.chars().count() > 160 {
        text.push_str("...");
    }
    (!text.is_empty()).then_some(text)
}

fn execution_input_hidden(key: &str) -> bool {
    matches!(
        key,
        "prompt"
            | "description"
            | "prompt_session_id"
            | "agent_session_id"
            | "revision_of"
            | "revision_asset_id"
            | "revision_request"
            | "width"
            | "height"
            | "fps"
            | "duration_s"
            | "count"
            | "n"
            | "seed"
            | "first_frame_asset_id"
            | "last_frame_asset_id"
            | "asset_id"
            | "mask_asset_id"
            | "first_frame_image"
            | "last_frame_image"
            | "mask_image"
            | "redraw_card"
            | "workflow"
    )
}

fn execution_parameter_hidden(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "api_key",
        "apikey",
        "secret",
        "token",
        "password",
        "cookie",
        "credential",
        "authorization",
        "private_key",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn safe_execution_value(value: &Value) -> bool {
    match value {
        Value::String(text) => !text.trim_start().starts_with("data:"),
        Value::Number(_) | Value::Bool(_) | Value::Null => true,
        Value::Array(items) => items.iter().all(safe_execution_value),
        Value::Object(_) => false,
    }
}

fn generated_filename(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "generated.jpg",
        "image/webp" => "generated.webp",
        "video/mp4" => "generated.mp4",
        "video/webm" => "generated.webm",
        "image/gif" => "generated.gif",
        "audio/mpeg" => "generated.mp3",
        "audio/wav" | "audio/x-wav" => "generated.wav",
        "audio/ogg" | "audio/opus" => "generated.ogg",
        "audio/flac" => "generated.flac",
        "audio/mp4" | "audio/aac" => "generated.m4a",
        _ => "generated.png",
    }
}

fn to_executor_error(error: GatewayError) -> ExecutorError {
    match error {
        GatewayError::Unavailable(message) => ExecutorError::Unavailable(message),
        GatewayError::Failed(message) => ExecutorError::Failed(message),
    }
}

pub fn is_loopback_url(raw: &str) -> bool {
    Url::parse(raw)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .map(|host| matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]"))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;

    use serde_json::json;

    use sdw_domain::asset::{Asset, AssetKind};
    use sdw_domain::ids::{AssetId, JobId, ProjectId};
    use sdw_domain::job::Job;
    use sdw_domain::project::Project;

    use super::*;
    use crate::cost::BudgetPolicy;
    use crate::ports::{
        CostAsk, CostGate, CostLedger, CostUsage, GeneratedMedia, ModelRoute, RepoResult,
    };
    use sdw_domain::cost::CostDecision;

    #[derive(Clone)]
    struct Route {
        route: Option<ModelRoute>,
    }

    impl ModelRouteResolver for Route {
        fn resolve(
            &self,
            _project_id: ProjectId,
            _kind: JobKind,
        ) -> Result<Option<ModelRoute>, String> {
            Ok(self.route.clone())
        }
    }

    struct Gateway {
        chat: Result<String, GatewayError>,
        media: Result<GeneratedMedia, GatewayError>,
        transcription: Result<crate::ports::Transcription, GatewayError>,
        vision: Result<crate::ports::VisionResult, GatewayError>,
        prompts: Mutex<Vec<String>>,
        media_requests: Mutex<Vec<crate::ports::MediaRequest>>,
        transcription_requests: Mutex<Vec<crate::ports::TranscriptionRequest>>,
        vision_requests: Mutex<Vec<crate::ports::VisionRequest>>,
        usage: crate::ports::UsageStats,
    }

    impl Gateway {
        fn text(text: &str) -> Self {
            Self {
                chat: Ok(text.into()),
                media: Err(GatewayError::Failed("not used".into())),
                transcription: Err(GatewayError::Failed("not used".into())),
                vision: Err(GatewayError::Failed("not used".into())),
                prompts: Mutex::new(Vec::new()),
                media_requests: Mutex::new(Vec::new()),
                transcription_requests: Mutex::new(Vec::new()),
                vision_requests: Mutex::new(Vec::new()),
                usage: crate::ports::UsageStats::default(),
            }
        }

        fn image(bytes: &[u8]) -> Self {
            Self::media(bytes, "image/png")
        }

        fn vision(text: &str) -> Self {
            Self {
                chat: Err(GatewayError::Failed("not used".into())),
                media: Err(GatewayError::Failed("not used".into())),
                transcription: Err(GatewayError::Failed("not used".into())),
                vision: Ok(crate::ports::VisionResult {
                    text: text.into(),
                    usage: crate::ports::UsageStats {
                        prompt_tokens: 120,
                        completion_tokens: 30,
                        ..crate::ports::UsageStats::default()
                    },
                }),
                prompts: Mutex::new(Vec::new()),
                media_requests: Mutex::new(Vec::new()),
                transcription_requests: Mutex::new(Vec::new()),
                vision_requests: Mutex::new(Vec::new()),
                usage: crate::ports::UsageStats::default(),
            }
        }

        fn asr(text: &str, seconds: f64) -> Self {
            Self {
                chat: Err(GatewayError::Failed("not used".into())),
                media: Err(GatewayError::Failed("not used".into())),
                transcription: Ok(crate::ports::Transcription {
                    text: text.into(),
                    seconds,
                    segments: vec![crate::ports::TranscriptionSegment {
                        start: 0.0,
                        end: seconds.max(1.0),
                        text: text.into(),
                    }],
                }),
                vision: Err(GatewayError::Failed("not used".into())),
                prompts: Mutex::new(Vec::new()),
                media_requests: Mutex::new(Vec::new()),
                transcription_requests: Mutex::new(Vec::new()),
                vision_requests: Mutex::new(Vec::new()),
                usage: crate::ports::UsageStats::default(),
            }
        }

        fn media(bytes: &[u8], mime: &str) -> Self {
            Self {
                chat: Err(GatewayError::Failed("not used".into())),
                media: Ok(GeneratedMedia {
                    bytes: bytes.to_vec(),
                    mime: mime.into(),
                    usage: crate::ports::UsageStats::default(),
                }),
                transcription: Err(GatewayError::Failed("not used".into())),
                vision: Err(GatewayError::Failed("not used".into())),
                prompts: Mutex::new(Vec::new()),
                media_requests: Mutex::new(Vec::new()),
                transcription_requests: Mutex::new(Vec::new()),
                vision_requests: Mutex::new(Vec::new()),
                usage: crate::ports::UsageStats::default(),
            }
        }
    }

    #[async_trait]
    impl ModelGateway for Gateway {
        async fn chat(
            &self,
            _route: &ModelRoute,
            prompt: &str,
            _max_tokens: u64,
        ) -> Result<String, GatewayError> {
            self.prompts.lock().unwrap().push(prompt.to_string());
            self.chat.clone()
        }

        async fn chat_with_usage(
            &self,
            route: &ModelRoute,
            prompt: &str,
            max_tokens: u64,
        ) -> Result<(String, crate::ports::UsageStats), GatewayError> {
            let text = self.chat(route, prompt, max_tokens).await?;
            Ok((text, self.usage))
        }

        async fn media(
            &self,
            _route: &ModelRoute,
            request: &crate::ports::MediaRequest,
        ) -> Result<GeneratedMedia, GatewayError> {
            self.prompts.lock().unwrap().push(request.prompt.clone());
            self.media_requests.lock().unwrap().push(request.clone());
            self.media.clone()
        }

        async fn transcribe(
            &self,
            _route: &ModelRoute,
            request: &crate::ports::TranscriptionRequest,
        ) -> Result<crate::ports::Transcription, GatewayError> {
            self.transcription_requests
                .lock()
                .unwrap()
                .push(request.clone());
            self.transcription.clone()
        }

        async fn vision(
            &self,
            _route: &ModelRoute,
            request: &crate::ports::VisionRequest,
        ) -> Result<crate::ports::VisionResult, GatewayError> {
            self.vision_requests.lock().unwrap().push(request.clone());
            self.vision.clone()
        }
    }

    type CapturedLabels = Vec<(AssetId, Vec<(String, String)>)>;

    #[derive(Default)]
    struct Sink {
        imports: Mutex<Vec<(ProjectId, String, Vec<u8>)>>,
        labels: Mutex<CapturedLabels>,
    }

    impl GeneratedAssetSink for Sink {
        fn import(
            &self,
            project_id: ProjectId,
            filename: &str,
            bytes: &[u8],
        ) -> Result<Asset, crate::error::AppError> {
            self.imports
                .lock()
                .unwrap()
                .push((project_id, filename.to_string(), bytes.to_vec()));
            Asset::new(
                AssetId::new(),
                project_id,
                None,
                AssetKind::Image,
                "hash",
                format!("assets/{filename}"),
                bytes.len() as u64,
            )
            .map_err(crate::error::AppError::Domain)
        }

        fn add_generated_labels(
            &self,
            asset_id: AssetId,
            labels: &[(String, String)],
        ) -> Result<(), crate::error::AppError> {
            self.labels
                .lock()
                .unwrap()
                .push((asset_id, labels.to_vec()));
            Ok(())
        }
    }

    struct TestEstimator {
        total: f64,
        threshold: f64,
    }

    impl crate::ports::CostEstimator for TestEstimator {
        fn estimate_text(
            &self,
            route: &ModelRoute,
            _prompt_chars: usize,
            _max_output_tokens: u64,
        ) -> sdw_domain::cost::CostEstimate {
            estimate(route, self.total)
        }

        fn estimate_media(
            &self,
            route: &ModelRoute,
            input: crate::ports::MediaCostInput,
        ) -> sdw_domain::cost::CostEstimate {
            estimate(route, self.total * input.count as f64)
        }

        fn threshold_cny(&self) -> f64 {
            self.threshold
        }

        fn actual_text_cost(
            &self,
            _route: &ModelRoute,
            prompt_tokens: u64,
            completion_tokens: u64,
        ) -> Option<f64> {
            Some((prompt_tokens + completion_tokens) as f64 / 1000.0)
        }
    }

    fn estimate(route: &ModelRoute, total: f64) -> sdw_domain::cost::CostEstimate {
        use sdw_domain::cost::{CostConfidence, CostEstimate, CostItem};
        CostEstimate::from_items(
            "CNY",
            CostConfidence::Official,
            "test",
            None,
            vec![CostItem::new(route.model.clone(), 1.0, "次", total, total)],
        )
    }

    struct TestGate {
        decision: Mutex<CostDecision>,
        asks: Mutex<Vec<CostAsk>>,
    }

    #[async_trait]
    impl CostGate for TestGate {
        async fn ask(
            &self,
            summary: String,
            estimate: sdw_domain::cost::CostEstimate,
            local_available: bool,
            local_reason: String,
        ) -> CostDecision {
            self.asks.lock().unwrap().push(CostAsk {
                id: "cost_1".into(),
                summary,
                estimate,
                local_available,
                local_reason,
                created_at: 0,
            });
            *self.decision.lock().unwrap()
        }

        async fn pending(&self) -> Option<CostAsk> {
            self.asks.lock().unwrap().last().cloned()
        }

        async fn answer(&self, _id: &str, decision: CostDecision) -> bool {
            *self.decision.lock().unwrap() = decision;
            true
        }
    }

    #[derive(Default)]
    struct TestLedger {
        usages: Mutex<Vec<CostUsage>>,
        updates: Mutex<Vec<(String, crate::ports::UsageUpdate)>>,
    }

    impl CostLedger for TestLedger {
        fn record(&self, usage: &CostUsage) -> RepoResult<()> {
            self.usages.lock().unwrap().push(usage.clone());
            Ok(())
        }

        fn update_usage(&self, id: &str, update: &crate::ports::UsageUpdate) -> RepoResult<bool> {
            self.updates.lock().unwrap().push((id.to_string(), *update));
            Ok(true)
        }

        fn month_total(&self, _currency: &str) -> RepoResult<f64> {
            Ok(self.usages.lock().unwrap().iter().map(|u| u.total).sum())
        }

        fn void_usage(&self, id: &str) -> RepoResult<bool> {
            let mut usages = self.usages.lock().unwrap();
            let before = usages.len();
            usages.retain(|usage| usage.id != id);
            Ok(usages.len() != before)
        }
    }

    fn cost_service(
        total: f64,
        decision: CostDecision,
    ) -> (Arc<CostService>, Arc<TestGate>, Arc<TestLedger>) {
        let gate = Arc::new(TestGate {
            decision: Mutex::new(decision),
            asks: Mutex::new(Vec::new()),
        });
        let ledger = Arc::new(TestLedger::default());
        let svc = CostService::new(
            Arc::new(TestEstimator {
                total,
                threshold: 1.0,
            }),
            gate.clone(),
            ledger.clone(),
            BudgetPolicy::default(),
        );
        (Arc::new(svc), gate, ledger)
    }

    fn route(base_url: &str) -> ModelRoute {
        ModelRoute {
            provider: "openai_compatible".into(),
            base_url: base_url.into(),
            model: "local".into(),
            api_key_env: None,
            timeout_secs: 60,
            options: json!({}),
        }
    }

    fn job(kind: JobKind, input: Value) -> Job {
        Job::new(JobId::new(), ProjectId::new(), kind, input).unwrap()
    }

    fn media_prompt(lead: &str) -> String {
        format!(
            "{lead}；{}",
            "主体动作与环境层次清晰，光线、色彩、材质和镜头构图具体可观察，保持人物与场景连续，画面无多余文字、无水印、无畸形肢体。".repeat(4)
        )
    }

    fn executor(
        route: Option<ModelRoute>,
        gateway: Arc<Gateway>,
        sink: Arc<Sink>,
    ) -> ModelExecutor {
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        executor_with_cost(route, gateway, sink, costs)
    }

    fn executor_with_cost(
        route: Option<ModelRoute>,
        gateway: Arc<dyn crate::ports::ModelGateway>,
        sink: Arc<Sink>,
        costs: Arc<CostService>,
    ) -> ModelExecutor {
        ModelExecutor::new(Arc::new(Route { route }), gateway, sink, costs)
    }

    #[tokio::test]
    async fn text_job_returns_gateway_text() {
        let gateway = Arc::new(Gateway::text("hello"));
        let sink = Arc::new(Sink::default());
        let ex = executor(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            sink,
        );
        let out = ex
            .execute(&job(JobKind::Text, json!({"prompt": "say hi"})))
            .await
            .unwrap();
        assert_eq!(out["text"], "hello");
        assert_eq!(gateway.prompts.lock().unwrap()[0], "say hi");
    }

    struct OneProject(Project);

    impl ProjectRepo for OneProject {
        fn insert(&self, _project: &Project) -> RepoResult<()> {
            Ok(())
        }
        fn list(&self, _limit: usize, _after: Option<&str>) -> RepoResult<Vec<Project>> {
            Ok(vec![self.0.clone()])
        }
        fn get(&self, id: &ProjectId) -> RepoResult<Option<Project>> {
            Ok((&self.0.id == id).then(|| self.0.clone()))
        }
        fn update(&self, _project: &Project) -> RepoResult<()> {
            Ok(())
        }
        fn delete(&self, _id: &ProjectId) -> RepoResult<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn image_edit_keeps_edit_request_first_and_skips_project_pollution_by_default() {
        let mut project = Project::new(ProjectId::new(), "p", "/tmp/p").unwrap();
        project.creative.visual_style = "冷蓝霓虹".into();
        let projects = OneProject(project.clone());
        let base = AssetId::new();
        let scene = AssetId::new();
        let job = Job::new(
            JobId::new(),
            project.id,
            JobKind::Image,
            json!({
                "prompt": "把背景换成雨夜天台",
                "asset_id": base.to_string(),
                "reference_assets": [{
                    "asset_id": scene.to_string(),
                    "role": "scene",
                    "description": "雨夜天台"
                }]
            }),
        )
        .unwrap();
        let (prompt, _) =
            prompt_from_project_job(&job, Some(&projects), None, None, 4, PromptDialect::Natural)
                .await
                .unwrap();
        assert!(prompt.starts_with("图1是待编辑底图。编辑要求：把背景换成雨夜天台"));
        assert!(prompt.contains("参考图分工：图1=底图（底图）；图2=场景参考（雨夜天台）"));
        assert!(
            !prompt.contains("冷蓝霓虹"),
            "图生图默认不应注入工程场景/风格"
        );
        assert!(prompt.contains("保持与底图一致"));

        let with_style = Job::new(
            JobId::new(),
            project.id,
            JobKind::Image,
            json!({
                "prompt": "把背景换成雨夜天台",
                "asset_id": base.to_string(),
                "include_project_settings": true,
                "include_style_card": true
            }),
        )
        .unwrap();
        let (prompt, _) = prompt_from_project_job(
            &with_style,
            Some(&projects),
            None,
            None,
            4,
            PromptDialect::Natural,
        )
        .await
        .unwrap();
        assert!(prompt.contains("冷蓝霓虹"));
        assert!(prompt.contains("不得覆盖编辑要求"));
    }

    #[tokio::test]
    async fn video_reference_images_are_resolved_for_gateway_and_prompt() {
        struct RefAsset(AssetId);
        impl crate::ports::AssetFileSource for RefAsset {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                assert_eq!(id, self.0);
                Ok(crate::ports::AssetBytes {
                    bytes: b"ref-png".to_vec(),
                    mime: "image/png".into(),
                })
            }
        }
        let ref_id = AssetId::new();
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let mut media_route = route("https://api.example.com/v1");
        media_route.provider = "ark".into();
        media_route.model = "doubao-seedance-2-0-fast-260128".into();
        let ex = ModelExecutor::new(
            Arc::new(Route {
                route: Some(media_route),
            }),
            gateway.clone(),
            sink,
            costs,
        )
        .with_asset_source(Arc::new(RefAsset(ref_id)));
        let out = ex
            .execute(&job(
                JobKind::Video,
                json!({
                    "prompt": "女主站在天台边缘",
                    "reference_assets": [{
                        "asset_id": ref_id.to_string(),
                        "role": "character_reference",
                        "description": "女主脸锁"
                    }]
                }),
            ))
            .await
            .unwrap();
        assert!(out["final_prompt"]
            .as_str()
            .unwrap()
            .contains("参考图分工：图1=角色参考（女主脸锁）"));
        let requests = gateway.media_requests.lock().unwrap();
        let refs = requests[0].options["reference_images"].as_array().unwrap();
        assert_eq!(refs[0]["label"], "图1");
        assert_eq!(refs[0]["role"], "character_reference");
        assert!(refs[0]["image_url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,"));
        assert_eq!(
            out["execution"]["references"]["reference_images"][0]["role"],
            "character_reference"
        );
        assert!(!serde_json::to_string(&out["execution"])
            .unwrap()
            .contains("data:image"));
    }

    #[test]
    fn video_frames_and_reference_images_are_mutually_exclusive() {
        let mut job = job(JobKind::Video, json!({}));
        job.input["first_frame_asset_id"] = json!(AssetId::new().to_string());
        job.input["reference_asset_ids"] = json!([AssetId::new().to_string()]);
        let err = collect_job_references(&job, None, None, 9).unwrap_err();
        assert!(err.to_string().contains("互斥"));
    }

    #[tokio::test]
    async fn post_tts_disables_video_audio_and_keeps_negative_out_of_voice() {
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let mut media_route = route("https://api.example.com/v1");
        media_route.provider = "minimax".into();
        media_route.model = "MiniMax-H3".into();
        let ex = ModelExecutor::new(
            Arc::new(Route {
                route: Some(media_route),
            }),
            gateway.clone(),
            sink,
            costs,
        );
        let out = ex
            .execute(&job(
                JobKind::Video,
                json!({
                    "prompt": "雨夜天台，女主回头",
                    "duration_s": 5,
                    "post_tts": true
                }),
            ))
            .await
            .unwrap();
        let prompt = out["final_prompt"].as_str().unwrap();
        assert!(prompt.contains("台词后配音"));
        assert!(prompt.contains("不生成对白或口型"));
        assert!(
            prompt.contains("避免："),
            "不支持的 negative 字段应补进提示词: {prompt}"
        );
        let requests = gateway.media_requests.lock().unwrap();
        assert_eq!(requests[0].options["generate_audio"], false);
    }

    #[tokio::test]
    async fn ark_prompt_receives_negative_as_text_and_keeps_prompt_extend_off() {
        let gateway = Arc::new(Gateway::image(b"png"));
        let ex = executor(
            Some(route("https://api.example.com/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
        );
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({"prompt": "雨夜天台", "negative": "换脸，现代服装"}),
            ))
            .await
            .unwrap();
        let prompt = out["final_prompt"].as_str().unwrap();
        assert!(prompt.contains("避免："));
        assert!(prompt.contains("换脸"));
        assert!(prompt.contains("现代服装"));
        let requests = gateway.media_requests.lock().unwrap();
        assert_eq!(requests[0].options["prompt_extend"], false);
    }

    #[tokio::test]
    async fn bailian_qwen_keeps_negative_in_native_field_and_injects_text_guard() {
        let gateway = Arc::new(Gateway::image(b"png"));
        let mut media_route = route("https://api.example.com/v1");
        media_route.provider = "bailian".into();
        media_route.model = "qwen-image-2.0".into();
        let ex = executor(
            Some(media_route),
            gateway.clone(),
            Arc::new(Sink::default()),
        );
        let out = ex
            .execute(&job(JobKind::Image, json!({"prompt": "雨夜天台上的女主"})))
            .await
            .unwrap();
        let prompt = out["final_prompt"].as_str().unwrap();
        assert!(
            !prompt.contains("避免："),
            "qwen 的负向词应走独立字段: {prompt}"
        );
        let requests = gateway.media_requests.lock().unwrap();
        let negative = requests[0].options["negative"].as_str().unwrap();
        assert!(negative.contains("可读文字"));
        assert!(negative.contains("水印"));
        assert!(negative.contains("分镜边框"));
        assert_eq!(
            out["execution"]["prompt"]["injection"]["negative_mode"],
            "separate"
        );
        assert_eq!(out["execution"]["prompt"]["injection"]["text_guard"], true);
        assert_eq!(out["execution"]["prompt"]["skill"]["auto_injected"], true);
    }

    #[tokio::test]
    async fn ark_inlines_negative_and_text_guard_into_prompt() {
        let gateway = Arc::new(Gateway::image(b"png"));
        let mut media_route = route("https://api.example.com/v1");
        media_route.provider = "ark".into();
        media_route.model = "doubao-seedream-5-0-pro-260628".into();
        let ex = executor(
            Some(media_route),
            gateway.clone(),
            Arc::new(Sink::default()),
        );
        let out = ex
            .execute(&job(JobKind::Image, json!({"prompt": "雨夜天台上的女主"})))
            .await
            .unwrap();
        let prompt = out["final_prompt"].as_str().unwrap();
        assert!(prompt.contains("避免："));
        assert!(prompt.contains("可读文字"));
        assert!(prompt.contains("伪文字乱码"));
        assert_eq!(
            out["execution"]["prompt"]["injection"]["negative_mode"],
            "inline"
        );
        assert_eq!(out["execution"]["prompt"]["skill"]["auto_injected"], true);
    }

    #[test]
    fn inline_image_edit_drops_abstract_preserve_negatives_but_keeps_visual_guard() {
        let mut ark_route = route("https://ark.cn-beijing.volces.com/api/v3");
        ark_route.provider = "ark".into();
        ark_route.model = "doubao-seedream-5-0-pro-260628".into();
        let edit_job = job(
            JobKind::Image,
            json!({
                "prompt": "把背景换成雪山日落",
                "asset_id": AssetId::new().to_string()
            }),
        );
        let negative = "无关新场景，改变人物姿势，改变构图，改变背景，白色边框，可读文字，水印";
        let injected = inject_route_prompt(
            &edit_job,
            &ark_route,
            "图1是待编辑底图，只替换背景，其余与底图一致。",
            negative,
            true,
        );
        assert!(injected.prompt.contains("避免："));
        assert!(!injected.prompt.contains("改变构图"), "{}", injected.prompt);
        assert!(
            !injected.prompt.contains("改变人物姿势"),
            "{}",
            injected.prompt
        );
        assert!(
            !injected.prompt.contains("无关新场景"),
            "{}",
            injected.prompt
        );
        assert!(injected.prompt.contains("白色边框"), "{}", injected.prompt);
        assert!(injected.prompt.contains("可读文字"), "{}", injected.prompt);

        let mut qwen_route = route("https://dashscope.aliyuncs.com/compatible-mode/v1");
        qwen_route.provider = "bailian".into();
        qwen_route.model = "qwen-image-2.0-pro".into();
        let separate = inject_route_prompt(
            &edit_job,
            &qwen_route,
            "图1是待编辑底图，只替换背景，其余与底图一致。",
            negative,
            true,
        );
        assert!(separate.negative.contains("改变构图"));
    }

    #[tokio::test]
    async fn explicit_on_screen_text_request_skips_text_guard() {
        assert!(job_requests_visible_text(&job(
            JobKind::Image,
            json!({"prompt": "海报上写着‘今日开业’四个大字"})
        )));
        assert!(!job_requests_visible_text(&job(
            JobKind::Image,
            json!({"prompt": "雨夜天台，不要文字和水印"})
        )));

        let gateway = Arc::new(Gateway::image(b"png"));
        let mut media_route = route("https://api.example.com/v1");
        media_route.provider = "ark".into();
        media_route.model = "doubao-seedream-5-0-pro-260628".into();
        let ex = executor(
            Some(media_route),
            gateway.clone(),
            Arc::new(Sink::default()),
        );
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({"prompt": "海报上写着‘今日开业’四个大字"}),
            ))
            .await
            .unwrap();
        let prompt = out["final_prompt"].as_str().unwrap();
        assert!(!prompt.contains("可读文字"));
        assert!(!prompt.contains("品牌标志"));
        assert_eq!(out["execution"]["prompt"]["injection"]["text_guard"], false);
    }

    #[tokio::test]
    async fn flux_omits_negative_and_injects_positive_guard() {
        let gateway = Arc::new(Gateway::image(b"png"));
        let mut media_route = route("http://127.0.0.1:8188");
        media_route.provider = "comfyui".into();
        media_route.model = "flux-klein-int8".into();
        let ex = executor(
            Some(media_route),
            gateway.clone(),
            Arc::new(Sink::default()),
        );
        let out = ex
            .execute(&job(JobKind::Image, json!({"prompt": "雨夜天台上的女主"})))
            .await
            .unwrap();
        let prompt = out["final_prompt"].as_str().unwrap();
        assert!(!prompt.contains("避免："));
        assert!(prompt.contains("招牌、纸面和界面区域保持空白无字"));
        let requests = gateway.media_requests.lock().unwrap();
        assert!(requests[0].options.get("negative").is_none());
        assert_eq!(
            out["execution"]["prompt"]["injection"]["negative_mode"],
            "omit"
        );
        assert_eq!(
            out["execution"]["prompt"]["injection"]["positive_guard_applied"],
            true
        );
    }

    #[tokio::test]
    async fn include_project_settings_can_be_disabled_per_job() {
        let mut project = Project::new(ProjectId::new(), "p", "/tmp/p").unwrap();
        project.creative.logline = "雨夜失忆侦探".into();
        project.creative.visual_style = "冷蓝霓虹".into();
        let projects = OneProject(project.clone());

        let with_context = Job::new(
            JobId::new(),
            project.id,
            JobKind::Image,
            json!({"prompt": "一只白猫", "ai_refine": false}),
        )
        .unwrap();
        let (prompt, _) = prompt_from_project_job(
            &with_context,
            Some(&projects),
            None,
            None,
            0,
            PromptDialect::Natural,
        )
        .await
        .unwrap();
        assert!(prompt.contains("一只白猫"));
        assert!(prompt.contains("冷蓝霓虹"));

        let without_context = Job::new(
            JobId::new(),
            project.id,
            JobKind::Image,
            json!({
                "prompt": "一只白猫",
                "ai_refine": false,
                "include_project_settings": false
            }),
        )
        .unwrap();
        let (prompt, _) = prompt_from_project_job(
            &without_context,
            Some(&projects),
            None,
            None,
            0,
            PromptDialect::Natural,
        )
        .await
        .unwrap();
        assert!(prompt.contains("一只白猫"));
        assert!(!prompt.contains("冷蓝霓虹"));
    }

    #[tokio::test]
    async fn image_job_imports_asset() {
        let gateway = Arc::new(Gateway::image(b"png"));
        let sink = Arc::new(Sink::default());
        let ex = executor(
            Some(route("http://localhost:8080/v1")),
            gateway,
            sink.clone(),
        );
        let out = ex
            .execute(&job(JobKind::Image, json!({"prompt": media_prompt("cat")})))
            .await
            .unwrap();
        assert!(out["asset_id"].as_str().is_some());
        assert_eq!(sink.imports.lock().unwrap()[0].1, "generated.png");
    }

    #[tokio::test]
    async fn generated_assets_record_actual_generation_parameters_as_labels() {
        let gateway = Arc::new(Gateway::image(b"png"));
        let sink = Arc::new(Sink::default());
        let mut model_route = route("http://localhost:8080/v1");
        model_route.provider = "ark".into();
        model_route.model = "seedream-4".into();
        model_route.options = json!({
            "steps": 50,
            "sampler": "dpmpp",
            "workflow": {"secret": "ignored"}
        });
        let ex = executor(Some(model_route), gateway, sink.clone());
        let generated = job(
            JobKind::Image,
            json!({
                "prompt": media_prompt("雨夜街角"),
                "width": 768,
                "height": 1280,
                "seed": 42,
                "n": 2,
                "steps": 30,
                "cfg": 7.5,
                "style_id": "noir",
                "aspect_ratio": "9:16",
                "first_frame_image": "data:image/png;base64,ignored"
            }),
        );
        let expected_job_id = generated.id.to_string();
        let out = ex.execute(&generated).await.unwrap();

        assert_eq!(out["asset_ids"].as_array().unwrap().len(), 2);
        let labels = sink.labels.lock().unwrap().clone();
        assert_eq!(labels.len(), 2);
        let value = |asset_index: usize, key: &str| {
            labels[asset_index]
                .1
                .iter()
                .find(|(item, _)| item == key)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(value(0, "origin"), Some("generated"));
        assert_eq!(value(0, "provider"), Some("ark"));
        assert_eq!(value(0, "model"), Some("seedream-4"));
        assert_eq!(value(0, "operation"), Some("generate"));
        assert_eq!(value(0, "width"), Some("768"));
        assert_eq!(value(0, "height"), Some("1280"));
        assert_eq!(value(0, "count"), Some("2"));
        assert_eq!(value(0, "steps"), Some("30"));
        assert_eq!(value(0, "cfg"), Some("7.5"));
        assert_eq!(value(0, "sampler"), Some("dpmpp"));
        assert_eq!(value(0, "style_id"), Some("noir"));
        assert_eq!(value(0, "aspect_ratio"), Some("9:16"));
        assert_eq!(value(0, "seed"), Some("42"));
        assert_eq!(value(1, "seed"), Some("43"));
        assert_eq!(value(0, "mime"), Some("image/png"));
        assert_eq!(value(0, "job_id"), Some(expected_job_id.as_str()));
        assert_eq!(value(1, "job_id"), Some(expected_job_id.as_str()));
        assert!(!labels
            .iter()
            .flat_map(|(_, items)| items)
            .any(|(_, value)| value.contains("data:image") || value.contains("secret")));
    }

    #[tokio::test]
    async fn batch_image_job_splits_into_single_invocations_and_aggregates_usage() {
        let mut base = Gateway::image(b"png");
        if let Ok(media) = &mut base.media {
            media.usage = UsageStats {
                media_seconds: 1.25,
                ..UsageStats::default()
            };
        }
        let gateway = Arc::new(base);
        let sink = Arc::new(Sink::default());
        let ex = executor(
            Some(route("https://api.example.com/v1")),
            gateway.clone(),
            sink.clone(),
        );
        let batch_job = job(
            JobKind::Image,
            json!({"prompt": media_prompt("cat"), "n": 3, "seed": 9}),
        );
        let out = ex.execute(&batch_job).await.unwrap();

        assert_eq!(out["asset_id"], out["asset_ids"][0]);
        assert_eq!(out["asset_ids"].as_array().unwrap().len(), 3);
        assert_eq!(out["assets"].as_array().unwrap().len(), 3);
        assert_eq!(out["count"], 3);
        assert_eq!(out["invocations"], 3);
        assert_eq!(out["usage"]["media_seconds"], 3.75);
        assert_eq!(sink.imports.lock().unwrap().len(), 3);

        let requests = gateway.media_requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests.iter().all(|request| request.count == 1));
        assert_eq!(requests[0].options["job_id"], format!("{}-1", batch_job.id));
        assert_eq!(requests[0].options["seed"], 9);
        assert_eq!(requests[1].options["seed"], 10);
        assert_eq!(requests[2].options["seed"], 11);
    }

    #[tokio::test]
    async fn execution_metadata_records_model_seed_and_references_without_data_url() {
        struct FrameSource(AssetId);
        impl crate::ports::AssetFileSource for FrameSource {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                if id != self.0 {
                    return Err(crate::error::AppError::not_found("frame"));
                }
                Ok(crate::ports::AssetBytes {
                    bytes: b"frame-png".to_vec(),
                    mime: "image/png".into(),
                })
            }
        }

        let frame_id = AssetId::new();
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let mut media_route = route("https://api.example.com/v1");
        media_route.provider = "ark".into();
        media_route.model = "doubao-seedance-2-0-fast-260128".into();
        let ex = ModelExecutor::new(
            Arc::new(Route {
                route: Some(media_route),
            }),
            gateway,
            sink,
            costs,
        )
        .with_asset_source(Arc::new(FrameSource(frame_id)));
        let out = ex
            .execute(&job(
                JobKind::Video,
                json!({
                    "prompt": media_prompt("雨夜跟拍"),
                    "width": 1280,
                    "height": 720,
                    "duration_s": 5,
                    "count": 2,
                    "seed": 11,
                    "steps": 20,
                    "sampler": "euler",
                    "first_frame_asset_id": frame_id.to_string()
                }),
            ))
            .await
            .unwrap();

        assert_eq!(out["execution"]["provider"], "ark");
        assert_eq!(out["execution"]["model"], "doubao-seedance-2-0-fast-260128");
        assert_eq!(out["execution"]["seed"], 11);
        assert_eq!(out["execution"]["seeds"], json!([11, 12]));
        assert_eq!(out["execution"]["width"], 1280);
        assert_eq!(out["execution"]["height"], 720);
        assert_eq!(out["execution"]["duration_s"], 5.0);
        assert_eq!(out["execution"]["parameters"]["steps"], 20);
        assert_eq!(out["execution"]["parameters"]["sampler"], "euler");
        assert_eq!(
            out["execution"]["references"]["first_frame_asset_id"],
            frame_id.to_string()
        );
        let serialized = serde_json::to_string(&out["execution"]).unwrap();
        assert!(!serialized.contains("data:image"));
        assert!(!serialized.contains("frame-png"));
    }

    #[tokio::test]
    async fn comfyui_generated_seed_is_recorded_from_the_actual_request() {
        let gateway = Arc::new(Gateway::image(b"png"));
        let sink = Arc::new(Sink::default());
        let mut comfy_route = route("http://127.0.0.1:8188");
        comfy_route.provider = "comfyui".into();
        comfy_route.model = "sdxl-fp8".into();
        let ex = executor(Some(comfy_route), gateway.clone(), sink);
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": media_prompt("雨夜街角"),
                    "ai_refine": false
                }),
            ))
            .await
            .unwrap();
        let request_seed = gateway.media_requests.lock().unwrap()[0].options["seed"]
            .as_u64()
            .expect("ComfyUI 请求必须带真实 seed");
        assert_eq!(out["seed"], request_seed);
        assert_eq!(out["execution"]["seed"], request_seed);
        assert_eq!(out["execution"]["seeds"], json!([request_seed]));
    }

    #[tokio::test]
    async fn explicit_ai_refine_false_skips_optimization_and_disables_provider_prompt_extend() {
        let gateway = Arc::new(Gateway::image(b"png"));
        let ex = executor(
            Some(route("http://localhost:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
        );
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({"prompt": "太短", "ai_refine": false}),
            ))
            .await
            .unwrap();
        assert!(out["final_prompt"].as_str().unwrap().contains("太短"));
        assert!(out["ai_refine"].is_null());
        let requests = gateway.media_requests.lock().unwrap();
        assert_eq!(requests[0].options["prompt_extend"], false);
        assert!(gateway
            .prompts
            .lock()
            .unwrap()
            .iter()
            .all(|prompt| !prompt.contains("用户原始要求")));
    }

    #[tokio::test]
    async fn image_job_auto_optimizes_prompt_by_default_and_keeps_provider_extend_off() {
        let mut gateway_value = Gateway::text(
            "雨夜天台，一位穿深色风衣的女主背对镜头回头，湿润地面反射冷蓝霓虹，低机位广角构图，细密雨丝与胶片颗粒清晰，电影感写实摄影。",
        );
        gateway_value.media = Ok(GeneratedMedia {
            bytes: b"png".to_vec(),
            mime: "image/png".into(),
            usage: crate::ports::UsageStats::default(),
        });
        let gateway = Arc::new(gateway_value);
        let ex = executor(
            Some(route("http://localhost:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
        );
        let input = json!({
            "prompt": "雨夜天台的回头女主，深色风衣，冷蓝霓虹",
            "ai_refine_rounds": 1
        });
        let out = ex.execute(&job(JobKind::Image, input)).await.unwrap();
        let prompt = out["final_prompt"].as_str().unwrap();
        assert!(prompt.contains("深色风衣的女主"));
        assert_eq!(out["ai_refine"]["rounds"], 1);
        let optimize_prompts = gateway.prompts.lock().unwrap();
        let first = &optimize_prompts[0];
        assert!(first.contains("用户原始要求（最高优先级，必须逐点覆盖）"));
        assert!(first.contains("雨夜天台的回头女主，深色风衣，冷蓝霓虹"));
        assert!(first.contains("确定性草稿"));
        let requests = gateway.media_requests.lock().unwrap();
        assert_eq!(requests[0].options["prompt_extend"], false);
    }

    #[tokio::test]
    async fn batch_video_job_applies_duration_fallback_per_invocation() {
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let sink = Arc::new(Sink::default());
        let ex = executor(
            Some(route("http://localhost:8080/v1")),
            gateway.clone(),
            sink.clone(),
        );
        let out = ex
            .execute(&job(
                JobKind::Video,
                json!({
                    "prompt": media_prompt("推镜"),
                    "count": 2,
                    "duration_s": 2.5
                }),
            ))
            .await
            .unwrap();

        assert_eq!(out["count"], 2);
        assert_eq!(out["usage"]["media_seconds"], 5.0);
        let requests = gateway.media_requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests
            .iter()
            .all(|request| request.count == 1 && request.duration_s == 2.5));
    }

    #[tokio::test]
    async fn batch_invocations_are_dispatched_concurrently() {
        #[derive(Default)]
        struct ConcurrentGateway {
            active: AtomicUsize,
            max_active: AtomicUsize,
            calls: AtomicUsize,
        }

        #[async_trait]
        impl crate::ports::ModelGateway for ConcurrentGateway {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                Err(GatewayError::Failed("not used".into()))
            }

            async fn media(
                &self,
                _route: &ModelRoute,
                request: &MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_active.fetch_max(active, Ordering::SeqCst);
                self.calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(20)).await;
                self.active.fetch_sub(1, Ordering::SeqCst);
                Ok(GeneratedMedia {
                    bytes: request.prompt.as_bytes().to_vec(),
                    mime: "image/png".into(),
                    usage: UsageStats::default(),
                })
            }
        }

        let gateway = Arc::new(ConcurrentGateway::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        );
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({"prompt": media_prompt("cat"), "n": 4}),
            ))
            .await
            .unwrap();

        assert_eq!(out["asset_ids"].as_array().unwrap().len(), 4);
        assert_eq!(gateway.calls.load(Ordering::SeqCst), 4);
        assert!(gateway.max_active.load(Ordering::SeqCst) >= 2);
    }

    #[tokio::test]
    async fn failed_primary_model_uses_next_candidate() {
        struct Candidates;

        impl ModelRouteResolver for Candidates {
            fn resolve(
                &self,
                _project_id: ProjectId,
                _kind: JobKind,
            ) -> Result<Option<ModelRoute>, String> {
                Ok(None)
            }

            fn resolve_candidates_for(
                &self,
                _project_id: ProjectId,
                _requirement: &ModelRouteRequirement,
            ) -> Result<Vec<ModelRoute>, String> {
                Ok(vec![
                    ModelRoute {
                        model: "primary".into(),
                        ..route("https://api.example.com/v1")
                    },
                    ModelRoute {
                        model: "backup".into(),
                        ..route("https://api.example.com/v1")
                    },
                ])
            }
        }

        struct FailoverGateway {
            called: Mutex<Vec<String>>,
        }

        #[async_trait]
        impl ModelGateway for FailoverGateway {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                Err(GatewayError::Failed("not used".into()))
            }

            async fn media(
                &self,
                route: &ModelRoute,
                _request: &MediaRequest,
            ) -> Result<crate::ports::GeneratedMedia, GatewayError> {
                self.called.lock().unwrap().push(route.model.clone());
                if route.model == "primary" {
                    return Err(GatewayError::Failed("模型未开通".into()));
                }
                Ok(crate::ports::GeneratedMedia {
                    bytes: b"backup-image".to_vec(),
                    mime: "image/png".into(),
                    usage: UsageStats::default(),
                })
            }
        }

        let gateway = Arc::new(FailoverGateway {
            called: Mutex::new(Vec::new()),
        });
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(Arc::new(Candidates), gateway.clone(), sink.clone(), costs);
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({"prompt": media_prompt("cat"), "n": 1, "ai_refine": false}),
            ))
            .await
            .unwrap();

        assert_eq!(out["model"], "backup");
        assert_eq!(out["fallback_from"], "primary");
        assert_eq!(out["fallback_used"], "backup");
        assert_eq!(out["fallback_index"], 1);
        assert_eq!(
            gateway.called.lock().unwrap().as_slice(),
            ["primary".to_string(), "backup".to_string()]
        );
        assert_eq!(sink.imports.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn failed_batch_invocation_takes_no_charge_but_keeps_successful_assets() {
        struct PartialBatchGateway {
            calls: Mutex<Vec<String>>,
        }

        #[async_trait]
        impl crate::ports::ModelGateway for PartialBatchGateway {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                Err(GatewayError::Failed("not used".into()))
            }

            async fn media(
                &self,
                _route: &ModelRoute,
                request: &MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                let job_id = request
                    .options
                    .get("job_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                self.calls.lock().unwrap().push(job_id.clone());
                if job_id.ends_with("-2") {
                    return Err(GatewayError::Failed("第二次调用失败".into()));
                }
                Ok(GeneratedMedia {
                    bytes: format!("image-{job_id}").into_bytes(),
                    mime: "image/png".into(),
                    usage: UsageStats::default(),
                })
            }
        }

        let gateway = Arc::new(PartialBatchGateway {
            calls: Mutex::new(Vec::new()),
        });
        let sink = Arc::new(Sink::default());
        let (costs, _gate, ledger) = cost_service(1.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            gateway.clone(),
            sink.clone(),
            costs,
        );
        let error = ex
            .execute(&job(
                JobKind::Image,
                json!({"prompt": media_prompt("cat"), "n": 3}),
            ))
            .await
            .unwrap_err();

        assert!(matches!(error, ExecutorError::Failed(message) if message.contains("第二次")));
        assert_eq!(gateway.calls.lock().unwrap().len(), 3);
        assert_eq!(sink.imports.lock().unwrap().len(), 2);
        assert_eq!(ledger.usages.lock().unwrap().len(), 2);
        assert_eq!(ledger.updates.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn image_edit_job_reads_base_and_mask() {
        struct EditAssets {
            base: AssetId,
            mask: AssetId,
        }
        impl crate::ports::AssetFileSource for EditAssets {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                if id == self.base {
                    return Ok(crate::ports::AssetBytes {
                        bytes: b"base-png".to_vec(),
                        mime: "image/png".into(),
                    });
                }
                if id == self.mask {
                    return Ok(crate::ports::AssetBytes {
                        bytes: b"mask-png".to_vec(),
                        mime: "image/png".into(),
                    });
                }
                Err(crate::error::AppError::not_found("missing"))
            }
        }

        struct EditGateway {
            requests: Mutex<Vec<crate::ports::ImageEditRequest>>,
        }
        #[async_trait]
        impl crate::ports::ModelGateway for EditGateway {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                Err(GatewayError::Failed("not used".into()))
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                Err(GatewayError::Failed("not used".into()))
            }
            async fn edit_image(
                &self,
                _route: &ModelRoute,
                request: &crate::ports::ImageEditRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                self.requests.lock().unwrap().push(request.clone());
                Ok(GeneratedMedia {
                    bytes: b"edited-png".to_vec(),
                    mime: "image/png".into(),
                    usage: crate::ports::UsageStats::default(),
                })
            }
        }

        let base = AssetId::new();
        let mask = AssetId::new();
        let gateway = Arc::new(EditGateway {
            requests: Mutex::new(Vec::new()),
        });
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(
            Arc::new(Route {
                route: Some(route("http://localhost:8080/v1")),
            }),
            gateway.clone(),
            sink.clone(),
            costs,
        )
        .with_asset_source(Arc::new(EditAssets { base, mask }));
        let prompt = media_prompt("把背景换成夜空");
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": prompt.clone(),
                    "asset_id": base.to_string(),
                    "mask_asset_id": mask.to_string(),
                    "width": 768,
                    "height": 512
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["edited"], true);
        assert!(out["asset_id"].as_str().is_some());
        assert_eq!(sink.imports.lock().unwrap()[0].2, b"edited-png");
        let requests = gateway.requests.lock().unwrap();
        assert_eq!(requests[0].bytes, b"base-png");
        assert!(requests[0].prompt.contains(&prompt));
        assert!(requests[0].prompt.contains("图1是待编辑底图"));
        assert!(requests[0].prompt.contains("保持与底图一致"));
        assert!(requests[0].prompt.contains("遮罩外保持底图不变"));
        assert_eq!(requests[0].width, 768);
        assert_eq!(requests[0].height, 512);
        assert_eq!(requests[0].mask.as_ref().unwrap().bytes, b"mask-png");
    }

    #[tokio::test]
    async fn rework_revision_asset_id_is_used_as_image_edit_base() {
        struct BaseAsset(AssetId);
        impl crate::ports::AssetFileSource for BaseAsset {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                assert_eq!(id, self.0);
                Ok(crate::ports::AssetBytes {
                    bytes: b"reviewed-png".to_vec(),
                    mime: "image/png".into(),
                })
            }
        }
        struct CaptureEdit {
            requests: Mutex<Vec<crate::ports::ImageEditRequest>>,
        }
        #[async_trait]
        impl crate::ports::ModelGateway for CaptureEdit {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                Err(GatewayError::Failed("not used".into()))
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                panic!("审阅修改必须走图片编辑而不是文生图");
            }
            async fn edit_image(
                &self,
                _route: &ModelRoute,
                request: &crate::ports::ImageEditRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                self.requests.lock().unwrap().push(request.clone());
                Ok(GeneratedMedia {
                    bytes: b"edited-from-reviewed".to_vec(),
                    mime: "image/png".into(),
                    usage: crate::ports::UsageStats::default(),
                })
            }
        }
        let reviewed = AssetId::new();
        let gateway = Arc::new(CaptureEdit {
            requests: Mutex::new(Vec::new()),
        });
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(
            Arc::new(Route {
                route: Some(route("http://localhost:8080/v1")),
            }),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(BaseAsset(reviewed)));
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": media_prompt("把背景换成海边"),
                    "revision_asset_id": reviewed.to_string(),
                    "ai_refine": false,
                    "width": 768,
                    "height": 512
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["edited"], true);
        let requests = gateway.requests.lock().unwrap();
        assert_eq!(requests[0].bytes, b"reviewed-png");
        assert!(requests[0].prompt.contains("保持与底图一致"));
        assert_eq!(
            out["execution"]["references"]["base_asset_id"],
            reviewed.to_string()
        );
    }

    #[tokio::test]
    async fn local_diffusion_edit_uses_non_chinese_target_prompt_and_english_negative() {
        struct BaseAsset(AssetId);
        impl crate::ports::AssetFileSource for BaseAsset {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                assert_eq!(id, self.0);
                Ok(crate::ports::AssetBytes {
                    bytes: b"base-png".to_vec(),
                    mime: "image/png".into(),
                })
            }
        }
        struct LocalEditGateway {
            chat_prompts: Mutex<Vec<String>>,
            requests: Mutex<Vec<crate::ports::ImageEditRequest>>,
        }
        #[async_trait]
        impl crate::ports::ModelGateway for LocalEditGateway {
            async fn chat(
                &self,
                _route: &ModelRoute,
                prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                self.chat_prompts.lock().unwrap().push(prompt.to_string());
                Ok("oil painting style, thick impasto brushstrokes, visible canvas texture, warm painterly colors".into())
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                panic!("图生图应走 edit_image");
            }
            async fn edit_image(
                &self,
                _route: &ModelRoute,
                request: &crate::ports::ImageEditRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                self.requests.lock().unwrap().push(request.clone());
                Ok(GeneratedMedia {
                    bytes: b"oil-png".to_vec(),
                    mime: "image/png".into(),
                    usage: crate::ports::UsageStats::default(),
                })
            }
        }
        let base = AssetId::new();
        let gateway = Arc::new(LocalEditGateway {
            chat_prompts: Mutex::new(Vec::new()),
            requests: Mutex::new(Vec::new()),
        });
        let mut local = route("http://127.0.0.1:8188");
        local.provider = "comfyui".into();
        local.model = "sd15-emaonly".into();
        local.options = json!({"workflow_ref": "sd15_i2i"});
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(
            Arc::new(Route { route: Some(local) }),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(BaseAsset(base)));
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": "把整张图改成油画风格，保留人物姿势和构图",
                    "asset_id": base.to_string(),
                    "ai_refine": true,
                    "ai_refine_rounds": 1
                }),
            ))
            .await
            .unwrap();
        let final_prompt = out["final_prompt"].as_str().unwrap();
        let request = &gateway.requests.lock().unwrap()[0];
        assert!(request.prompt.contains("oil painting style"));
        assert!(!prompt_contains_cjk(&request.prompt), "{}", request.prompt);
        assert!(!request.prompt.contains("图1是待编辑底图"));
        assert!(!request.prompt.contains("保持与底图一致"));
        assert!(!request.prompt.contains("避免："));
        assert_eq!(final_prompt, request.prompt);
        let negative = request.options["negative"].as_str().unwrap();
        assert!(negative.contains("low quality"));
        assert!(negative.contains("watermark"));
        assert!(negative.contains("readable text"));
        assert!(!prompt_contains_cjk(negative), "{negative}");
        assert!(gateway.chat_prompts.lock().unwrap()[0].contains("本地扩散模型"));
        assert_eq!(
            out["execution"]["prompt"]["skill"]["dialect"],
            "diffusion_tags"
        );
        assert_eq!(
            out["execution"]["prompt"]["injection"]["negative_mode"],
            "separate"
        );
        assert_eq!(
            out["execution"]["prompt"]["injection"]["dialect"],
            "diffusion_tags"
        );
    }

    #[tokio::test]
    async fn local_diffusion_edit_without_ai_refine_skips_chinese_edit_scaffold() {
        struct OneAsset(AssetId);
        impl crate::ports::AssetFileSource for OneAsset {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                assert_eq!(id, self.0);
                Ok(crate::ports::AssetBytes {
                    bytes: b"base-png".to_vec(),
                    mime: "image/png".into(),
                })
            }
        }
        struct CaptureEdit {
            requests: Mutex<Vec<crate::ports::ImageEditRequest>>,
        }
        #[async_trait]
        impl crate::ports::ModelGateway for CaptureEdit {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                panic!("ai_refine=false 不应调用文本模型");
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                panic!("图生图应走 edit_image");
            }
            async fn edit_image(
                &self,
                _route: &ModelRoute,
                request: &crate::ports::ImageEditRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                self.requests.lock().unwrap().push(request.clone());
                Ok(GeneratedMedia {
                    bytes: b"edited-png".to_vec(),
                    mime: "image/png".into(),
                    usage: crate::ports::UsageStats::default(),
                })
            }
        }
        let base = AssetId::new();
        let gateway = Arc::new(CaptureEdit {
            requests: Mutex::new(Vec::new()),
        });
        let mut local = route("http://127.0.0.1:8188");
        local.provider = "comfyui".into();
        local.model = "sd15-emaonly".into();
        local.options = json!({"workflow_ref": "sd15_i2i"});
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(
            Arc::new(Route { route: Some(local) }),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(OneAsset(base)));
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": "把整张图改成油画风格，保留人物姿势和构图",
                    "asset_id": base.to_string(),
                    "ai_refine": false,
                    "negative": "换脸，水印"
                }),
            ))
            .await
            .unwrap();
        {
            let requests = gateway.requests.lock().unwrap();
            let request = &requests[0];
            assert!(request.prompt.contains("把整张图改成油画风格"));
            assert!(!request.prompt.contains("图1是待编辑底图"));
            assert!(!request.prompt.contains("保持与底图一致"));
            assert!(!request.prompt.contains("遮罩外保持底图不变"));
            assert!(!request.prompt.contains("避免："));
            let negative = request.options["negative"].as_str().unwrap();
            assert!(negative.contains("low quality"));
            assert!(negative.contains("watermark"));
            assert!(!prompt_contains_cjk(negative), "{negative}");
            assert_eq!(request.options["denoise"], 0.35);
            assert_eq!(request.options["preserve_face"], true);
            assert_eq!((request.width, request.height), (512, 512));
        }
        assert_eq!(
            out["execution"]["prompt"]["skill"]["dialect"],
            "diffusion_tags"
        );
        assert_eq!(out["execution"]["prompt"]["skill"]["assembly"], "four_part");

        let face_out = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": "让女孩微笑并改变表情",
                    "asset_id": base.to_string(),
                    "ai_refine": false
                }),
            ))
            .await
            .unwrap();
        assert_eq!(face_out["edited"], true);
        let requests = gateway.requests.lock().unwrap();
        assert_eq!(requests[1].options["preserve_face"], false);
    }

    #[tokio::test]
    async fn ai_fills_prompt_template_and_applies_valid_model_parameters_but_keeps_user_overrides()
    {
        struct OneAsset(AssetId);
        impl crate::ports::AssetFileSource for OneAsset {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                assert_eq!(id, self.0);
                Ok(crate::ports::AssetBytes {
                    bytes: b"base-png".to_vec(),
                    mime: "image/png".into(),
                })
            }
        }
        struct CaptureEdit {
            chat_prompts: Mutex<Vec<String>>,
            requests: Mutex<Vec<crate::ports::ImageEditRequest>>,
        }
        #[async_trait]
        impl crate::ports::ModelGateway for CaptureEdit {
            async fn chat(
                &self,
                _route: &ModelRoute,
                prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                self.chat_prompts.lock().unwrap().push(prompt.to_string());
                Ok(r#"{
                    "prompt": "oil painting, thick impasto brushstrokes, visible canvas texture",
                    "parameters": {"steps": 14, "cfg": 6.5, "sampler": "dpmpp_2m", "scheduler": "karras", "denoise": 0.38, "bogus": 1}
                }"#
                .into())
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                panic!("图生图应走 edit_image");
            }
            async fn edit_image(
                &self,
                _route: &ModelRoute,
                request: &crate::ports::ImageEditRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                self.requests.lock().unwrap().push(request.clone());
                Ok(GeneratedMedia {
                    bytes: b"edited-png".to_vec(),
                    mime: "image/png".into(),
                    usage: crate::ports::UsageStats::default(),
                })
            }
        }
        let base = AssetId::new();
        let gateway = Arc::new(CaptureEdit {
            chat_prompts: Mutex::new(Vec::new()),
            requests: Mutex::new(Vec::new()),
        });
        let mut local = route("http://127.0.0.1:8188");
        local.provider = "comfyui".into();
        local.model = "sd15-emaonly".into();
        local.options = json!({"workflow_ref": "sd15_i2i"});
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(
            Arc::new(Route { route: Some(local) }),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(OneAsset(base)));
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": "把整张图改成油画风格，保留人物姿势和构图",
                    "asset_id": base.to_string(),
                    "ai_refine": true,
                    "ai_refine_rounds": 1,
                    // 用户显式设置的 cfg 必须压过 AI 推荐的 6.5
                    "cfg": 8.0
                }),
            ))
            .await
            .unwrap();
        let request = &gateway.requests.lock().unwrap()[0];
        assert_eq!(
            request.prompt,
            "oil painting, thick impasto brushstrokes, visible canvas texture"
        );
        assert_eq!(request.options["steps"], 14);
        assert_eq!(request.options["cfg"], 8.0);
        assert_eq!(request.options["sampler"], "dpmpp_2m");
        assert_eq!(request.options["scheduler"], "karras");
        assert_eq!(request.options["denoise"], 0.38);
        assert!(request.options.get("bogus").is_none());
        assert_eq!(
            out["execution"]["prompt"]["refine"]["applied_parameters"]["steps"],
            14
        );
        assert_eq!(
            out["execution"]["prompt"]["refine"]["applied_parameters"]["cfg"],
            6.5
        );
        assert_eq!(
            out["execution"]["prompt"]["skill"]["profile_id"],
            "comfyui-sd15-i2i"
        );
        let prompts = gateway.chat_prompts.lock().unwrap();
        assert!(prompts[0].contains("目标模型专属提示词模板：comfyui-sd15-i2i"));
        assert!(prompts[0].contains("模型细节参数自动设置"));
    }

    #[test]
    fn local_diffusion_style_edit_denoise_only_drops_for_content_edits() {
        assert_eq!(
            local_diffusion_edit_denoise("把整张图改成油画风格，保留人物姿势和构图"),
            Some(0.35)
        );
        assert_eq!(
            local_diffusion_edit_denoise("turn the photo into a watercolor painting"),
            Some(0.35)
        );
        assert_eq!(
            local_diffusion_edit_denoise("把背景换成雪山日落"),
            Some(0.5)
        );
        assert_eq!(
            local_diffusion_edit_denoise("把风衣换成红色羽绒服，整体改成油画风格"),
            Some(0.5)
        );
        assert_eq!(local_diffusion_edit_denoise("去掉水印和文字"), Some(0.5));
        assert_eq!(
            local_diffusion_edit_denoise("让画面变成二次元动漫风格"),
            Some(0.35)
        );
    }

    #[test]
    fn image_edit_negative_terms_follow_requested_changes_and_forbid_border() {
        let bg = image_edit_preserve_negative_terms("把背景换成雪山日落，其他不变");
        assert!(!bg.contains(&"改变背景"));
        assert!(bg.contains(&"改变人物姿势"));
        assert!(bg.contains(&"改变人脸"));
        assert!(bg.contains(&"换脸"));
        assert!(bg.contains(&"人物不一致"));
        assert!(bg.contains(&"改变人物年龄"));
        assert!(bg.contains(&"人物变年轻"));
        let face = image_edit_preserve_negative_terms("把人物换脸成另一个人");
        assert!(!face.contains(&"换脸"));
        assert!(!face.contains(&"改变人脸"));
        let age = image_edit_preserve_negative_terms("把老人变年轻一点，背景不变");
        assert!(!age.contains(&"改变人物年龄"));
        assert!(!age.contains(&"人物变年轻"));
        assert!(bg.contains(&"白色边框"));
        let outfit = image_edit_preserve_negative_terms("把女主的深色风衣换成红色羽绒服");
        assert!(!outfit.contains(&"改变服装"));
        assert!(outfit.contains(&"改变背景"));
        let framed = image_edit_preserve_negative_terms("给照片加一个复古相框");
        assert!(!framed.contains(&"装饰画框"));
        assert!(!framed.contains(&"白色边框"));
    }

    #[test]
    fn face_change_detection_ignores_preserve_clauses() {
        assert!(image_edit_requests_face_change(
            "把老人变年轻一点，背景不变"
        ));
        assert!(image_edit_requests_face_change("让女孩微笑"));
        assert!(image_edit_requests_face_change("把表情改成惊讶"));
        assert!(image_edit_requests_face_change("换脸成另一个人"));
        assert!(!image_edit_requests_face_change(
            "把背景换成雪山日落，保持人物脸部与年龄不变"
        ));
        assert!(!image_edit_requests_face_change("把深色风衣换成红色羽绒服"));
        assert!(!image_edit_requests_face_change(
            "把整张图改成油画风格，保留人物姿势和构图"
        ));
    }

    #[test]
    fn qwen_image_20_base_edit_gets_concise_instruction_but_pro_does_not() {
        for model in ["qwen-image-2.0", "qwen-image-2.0-2026-03-03"] {
            let instruction = image_edit_refine_instruction(model, false);
            assert!(instruction.contains("100 个汉字以内"), "{model}");
        }
        for model in [
            "qwen-image-2.0-pro",
            "qwen-image-2.0-pro-2026-06-22",
            "qwen-image-2.1-pro",
            "qwen-image-3.0-pro",
            "doubao-seedream-5-0-pro-260628",
        ] {
            let instruction = image_edit_refine_instruction(model, false);
            assert!(!instruction.contains("100 个汉字以内"), "{model}");
        }
        let generic = image_edit_refine_instruction("qwen-image-2.0-pro", false);
        assert!(generic.contains("多处修改"));
        assert!(generic.contains("不裁切"));
        assert!(generic.contains("整体替换为新场景"));
        assert!(generic.contains("换装"));
        assert!(generic.contains("腰带"));
        assert!(generic.contains("年龄阶段"));
        assert!(generic.contains("更老或更年轻"));
    }

    #[tokio::test]
    async fn image_edit_optimizes_edit_prompt_and_preserves_unmentioned_parts() {
        struct OneAsset(AssetId);
        impl crate::ports::AssetFileSource for OneAsset {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                assert_eq!(id, self.0);
                Ok(crate::ports::AssetBytes {
                    bytes: b"base-png".to_vec(),
                    mime: "image/png".into(),
                })
            }
        }
        struct CaptureEdit {
            prompts: Mutex<Vec<String>>,
            requests: Mutex<Vec<crate::ports::ImageEditRequest>>,
        }
        #[async_trait]
        impl crate::ports::ModelGateway for CaptureEdit {
            async fn chat(
                &self,
                _route: &ModelRoute,
                prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                self.prompts.lock().unwrap().push(prompt.to_string());
                Ok("以图1为底图，把整张画面改写为二次元赛璐璐画风，保持与底图一致的人物姿势、构图和背景，不新增文字或水印。".into())
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                panic!("图生图应走 edit_image");
            }
            async fn edit_image(
                &self,
                _route: &ModelRoute,
                request: &crate::ports::ImageEditRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                self.requests.lock().unwrap().push(request.clone());
                Ok(GeneratedMedia {
                    bytes: b"anime-png".to_vec(),
                    mime: "image/png".into(),
                    usage: crate::ports::UsageStats::default(),
                })
            }
        }

        let base = AssetId::new();
        let gateway = Arc::new(CaptureEdit {
            prompts: Mutex::new(Vec::new()),
            requests: Mutex::new(Vec::new()),
        });
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(
            Arc::new(Route {
                route: Some(route("http://localhost:8080/v1")),
            }),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(OneAsset(base)));
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": "二次元化，把背景换成雪山",
                    "asset_id": base.to_string(),
                    "ai_refine": true,
                    "ai_refine_rounds": 1
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["edited"], true);
        let requests = gateway.requests.lock().unwrap();
        let prompt = &requests[0].prompt;
        assert!(prompt.contains("二次元"));
        assert!(prompt.contains("保持与底图一致"));
        assert_eq!(out["ai_refine"]["rounds"], 1);
        let prompts = gateway.prompts.lock().unwrap();
        assert!(prompts[0].contains("用户原始要求（最高优先级，必须逐点覆盖）"));
        assert!(prompts[0].contains("二次元化，把背景换成雪山"));
        assert!(prompts[0].contains("禁止猜测或补充底图里具体"));
        assert!(prompts[0].contains("图1是待编辑底图"));
        assert_eq!(
            requests[0].options["negative"]
                .as_str()
                .unwrap()
                .contains("水印"),
            true
        );
    }

    #[tokio::test]
    async fn image_edit_fits_requested_box_to_base_aspect_ratio() {
        struct BigPngAsset(AssetId);
        impl crate::ports::AssetFileSource for BigPngAsset {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                assert_eq!(id, self.0);
                Ok(crate::ports::AssetBytes {
                    bytes: include_bytes!("../../../fixtures/v2/big.png").to_vec(),
                    mime: "image/png".into(),
                })
            }
        }
        struct CaptureEdit {
            requests: Mutex<Vec<crate::ports::ImageEditRequest>>,
        }
        #[async_trait]
        impl crate::ports::ModelGateway for CaptureEdit {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                panic!("图生图不应调用文本模型");
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                panic!("图生图应走 edit_image");
            }
            async fn edit_image(
                &self,
                _route: &ModelRoute,
                request: &crate::ports::ImageEditRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                self.requests.lock().unwrap().push(request.clone());
                Ok(GeneratedMedia {
                    bytes: b"edited-png".to_vec(),
                    mime: "image/png".into(),
                    usage: crate::ports::UsageStats::default(),
                })
            }
        }
        let base = AssetId::new();
        let gateway = Arc::new(CaptureEdit {
            requests: Mutex::new(Vec::new()),
        });
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(
            Arc::new(Route {
                route: Some(route("http://localhost:8080/v1")),
            }),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(BigPngAsset(base)));
        ex.execute(&job(
            JobKind::Image,
            json!({
                "prompt": "二次元化",
                "asset_id": base.to_string(),
                "ai_refine": false,
                "width": 1024,
                "height": 1024
            }),
        ))
        .await
        .unwrap();
        let requests = gateway.requests.lock().unwrap();
        // fixtures/v2/big.png 是 320x180（16:9），放进 1024x1024 应得到 1024x576。
        assert_eq!(requests[0].width, 1024);
        assert_eq!(requests[0].height, 576);
    }

    #[tokio::test]
    async fn image_edit_rejects_non_image_base() {
        struct AudioAsset;
        impl crate::ports::AssetFileSource for AudioAsset {
            fn read(
                &self,
                _id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                Ok(crate::ports::AssetBytes {
                    bytes: b"wav".to_vec(),
                    mime: "audio/wav".into(),
                })
            }
        }
        let ex = executor(
            Some(route("http://localhost:8080/v1")),
            Arc::new(Gateway::image(b"png")),
            Arc::new(Sink::default()),
        )
        .with_asset_source(Arc::new(AudioAsset));
        let error = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": media_prompt("重绘"),
                    "asset_id": AssetId::new().to_string()
                }),
            ))
            .await
            .unwrap_err();
        assert!(matches!(error, ExecutorError::Failed(message) if message.contains("图片")));
    }

    struct Scripted {
        replies: Mutex<std::collections::VecDeque<String>>,
        calls: Mutex<Vec<String>>,
    }

    impl Scripted {
        fn new(replies: Vec<String>) -> Self {
            Self {
                replies: Mutex::new(replies.into()),
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl crate::ports::ModelGateway for Scripted {
        async fn chat(
            &self,
            _route: &ModelRoute,
            prompt: &str,
            max_tokens: u64,
        ) -> Result<String, GatewayError> {
            self.chat_with_usage(_route, prompt, max_tokens)
                .await
                .map(|(text, _)| text)
        }
        async fn chat_with_usage(
            &self,
            _route: &ModelRoute,
            prompt: &str,
            _max_tokens: u64,
        ) -> Result<(String, crate::ports::UsageStats), GatewayError> {
            self.calls.lock().unwrap().push(prompt.to_string());
            let reply = self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| GatewayError::Failed("没有预设回复".into()))?;
            Ok((
                reply,
                crate::ports::UsageStats {
                    prompt_tokens: 100,
                    completion_tokens: 20,
                    ..crate::ports::UsageStats::default()
                },
            ))
        }
        async fn media(
            &self,
            _route: &ModelRoute,
            _request: &crate::ports::MediaRequest,
        ) -> Result<GeneratedMedia, GatewayError> {
            Err(GatewayError::Failed("not used".into()))
        }
    }

    fn blockout_job() -> Job {
        job(
            JobKind::Text,
            json!({"prompt": "两个人隔着桌子对峙", "format": "blockout"}),
        )
    }

    #[test]
    fn normalizes_loose_model_output() {
        let raw = r##"```json
{"version":1,
 "camera":{"position":[3,3,3],"target":[3,3,3],"fov":200},
 "objects":[
   {"id":"a","type":"cube","position":[0,1],"size":[2,3],"material":"wood"},
   {"id":"a","type":"ground","position":[0,0],"size":[10,10]},
   {"type":"circle","position":[1,1,1],"size":2,"color":"#abc"}
 ],
 "lights":[{"position":[1,2],"intensity":50}]}
```"##;
        let scene = parse_blockout_scene(raw).unwrap();
        assert_eq!(scene.objects.len(), 3);
        assert_eq!(scene.objects[0].kind.as_str(), "box");
        assert_eq!(scene.objects[0].position, [0.0, 1.0, 0.0]);
        assert_eq!(scene.objects[0].size, [2.0, 3.0, 1.0]);
        assert_eq!(scene.objects[1].id, "a_2");
        assert_eq!(scene.objects[1].kind.as_str(), "plane");
        assert_eq!(scene.objects[1].size, [10.0, 1.0, 10.0]);
        assert_eq!(scene.objects[2].id, "obj_3");
        assert_eq!(scene.objects[2].kind.as_str(), "cylinder");
        assert_eq!(scene.objects[2].size, [2.0, 2.0, 2.0]);
        assert_eq!(scene.objects[2].color.as_deref(), Some("#aabbcc"));
        assert_eq!(scene.camera.fov, 120.0);
        assert_ne!(scene.camera.position, scene.camera.target);
        assert_eq!(scene.lights[0].intensity, 10.0);
    }

    #[tokio::test]
    async fn blockout_plan_parses_fenced_json() {
        let scene = sdw_domain::blockout::BlockoutScene::template();
        let reply = format!("```json\n{}\n```", serde_json::to_string(&scene).unwrap());
        let gateway = Arc::new(Scripted::new(vec![reply]));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        );
        let out = ex.execute(&blockout_job()).await.unwrap();
        assert_eq!(out["attempts"], 1);
        assert_eq!(
            out["scene"]["objects"].as_array().unwrap().len(),
            scene.objects.len()
        );
        assert_eq!(out["usage"]["prompt_tokens"], 100);
        let calls = gateway.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].contains("两个人隔着桌子对峙"));
        assert!(calls[0].contains("3D 白模"));
    }

    #[tokio::test]
    async fn blockout_plan_repairs_once() {
        let scene = sdw_domain::blockout::BlockoutScene::template();
        let good = serde_json::to_string(&scene).unwrap();
        let gateway = Arc::new(Scripted::new(vec!["这不是 JSON".to_string(), good]));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        );
        let out = ex.execute(&blockout_job()).await.unwrap();
        assert_eq!(out["attempts"], 2);
        assert_eq!(out["usage"]["prompt_tokens"], 200);
        assert_eq!(gateway.calls.lock().unwrap().len(), 2);
        assert!(gateway.calls.lock().unwrap()[1].contains("上一次输出不合法"));
    }

    #[tokio::test]
    async fn blockout_plan_rejects_two_bad_outputs() {
        let gateway = Arc::new(Scripted::new(vec![
            "nope".to_string(),
            "still nope".to_string(),
        ]));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway,
            Arc::new(Sink::default()),
            costs,
        );
        let error = ex.execute(&blockout_job()).await.unwrap_err();
        assert!(matches!(error, ExecutorError::Failed(message) if message.contains("两次")));
    }

    #[tokio::test]
    async fn audio_job_imports_asset() {
        let gateway = Arc::new(Gateway::media(b"mp3", "audio/mpeg"));
        let sink = Arc::new(Sink::default());
        let ex = executor(
            Some(route("http://localhost:8080/v1")),
            gateway,
            sink.clone(),
        );
        let out = ex
            .execute(&job(
                JobKind::Audio,
                json!({"prompt": "读这句话", "voice": "alloy"}),
            ))
            .await
            .unwrap();
        assert!(out["asset_id"].as_str().is_some());
        assert_eq!(sink.imports.lock().unwrap()[0].1, "generated.mp3");
    }

    #[tokio::test]
    async fn unconfigured_and_unsupported_are_unavailable() {
        let gateway = Arc::new(Gateway::text("x"));
        let sink = Arc::new(Sink::default());
        let text_job = job(JobKind::Text, json!({"prompt": "x"}));

        let ex = executor(None, gateway.clone(), sink.clone());
        assert!(matches!(
            ex.execute(&text_job).await.unwrap_err(),
            ExecutorError::Unavailable(_)
        ));

        let ex = executor(Some(route("http://127.0.0.1:8080/v1")), gateway, sink);
        assert!(matches!(
            ex.execute(&job(JobKind::Other, json!({"prompt": "x"})))
                .await
                .unwrap_err(),
            ExecutorError::Unavailable(_)
        ));
    }

    struct Frames {
        bytes: Vec<u8>,
        mime: &'static str,
    }

    impl crate::ports::AssetFileSource for Frames {
        fn read(&self, _id: AssetId) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
            Ok(crate::ports::AssetBytes {
                bytes: self.bytes.clone(),
                mime: self.mime.to_string(),
            })
        }
    }

    #[tokio::test]
    async fn vision_job_reads_image_and_returns_analysis() {
        let gateway = Arc::new(Gateway::vision("一只猫在窗边"));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let frames = Arc::new(Frames {
            bytes: b"png-bytes".to_vec(),
            mime: "image/png",
        });
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(frames);
        let out = ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": "描述画面"
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["text"], "一只猫在窗边");
        let requests = gateway.vision_requests.lock().unwrap();
        assert_eq!(requests[0].bytes, b"png-bytes");
        assert_eq!(requests[0].mime, "image/png");
        assert_eq!(requests[0].prompt, "描述画面");
    }

    #[tokio::test]
    async fn vision_shot_job_describes_each_shot_at_midpoint() {
        struct Shots(Vec<(f64, f64)>);
        impl crate::ports::ShotDetector for Shots {
            fn detect(
                &self,
                _bytes: &[u8],
                extension: &str,
            ) -> Result<crate::ports::DetectedShots, String> {
                assert_eq!(extension, "mp4");
                Ok(crate::ports::DetectedShots {
                    duration_s: 10.0,
                    shots: self.0.clone(),
                })
            }
        }
        #[derive(Default)]
        struct Extractor {
            at: Mutex<Vec<f64>>,
        }
        impl crate::ports::FrameExtractor for Extractor {
            fn extract(
                &self,
                _bytes: &[u8],
                extension: &str,
                at_s: f64,
            ) -> Result<crate::ports::AssetBytes, String> {
                assert_eq!(extension, "mp4");
                self.at.lock().unwrap().push(at_s);
                Ok(crate::ports::AssetBytes {
                    bytes: b"jpeg".to_vec(),
                    mime: "image/jpeg".into(),
                })
            }
        }

        let gateway = Arc::new(Gateway::vision("镜头描述"));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let extractor = Arc::new(Extractor::default());
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(Frames {
            bytes: b"mp4-bytes".to_vec(),
            mime: "video/mp4",
        }))
        .with_video_tools(
            Arc::new(Shots(vec![(0.0, 4.0), (4.0, 7.0), (7.0, 10.0)])),
            extractor.clone(),
        );

        let out = ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": "描述画面",
                    "shots": true
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["shot_count"], 3);
        assert_eq!(out["shots"][1]["start_s"], 4.0);
        assert_eq!(out["shots"][1]["text"], "镜头描述");
        assert_eq!(out["usage"]["prompt_tokens"], 360);
        assert_eq!(*extractor.at.lock().unwrap(), vec![2.0, 5.5, 8.5]);
        assert_eq!(gateway.vision_requests.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn vision_shot_job_injects_motion_evidence_and_keeps_visual_output() {
        struct Shots {
            fail: bool,
        }
        impl crate::ports::ShotDetector for Shots {
            fn detect(
                &self,
                _bytes: &[u8],
                _extension: &str,
            ) -> Result<crate::ports::DetectedShots, String> {
                Ok(crate::ports::DetectedShots {
                    duration_s: 4.0,
                    shots: vec![(0.0, 4.0)],
                })
            }

            fn analyze_motion(
                &self,
                _bytes: &[u8],
                _extension: &str,
                _shots: &[(f64, f64)],
            ) -> Result<Vec<crate::ports::ShotMotionEvidence>, String> {
                if self.fail {
                    return Err("motion decoder failed".into());
                }
                Ok(vec![crate::ports::ShotMotionEvidence {
                    start_s: 0.0,
                    end_s: 4.0,
                    sampled_frames: 16,
                    sample_interval_s: 0.25,
                    mean_luma: 80.0,
                    mean_frame_diff: 0.0,
                    changed_pixel_ratio: 0.0,
                    freeze_ratio: 1.0,
                    global_shift_x_pct_per_s: 0.0,
                    global_shift_y_pct_per_s: 0.0,
                    motion_hint: crate::ports::ShotMotionHint::Frozen,
                }])
            }
        }
        struct Extractor;
        impl crate::ports::FrameExtractor for Extractor {
            fn extract(
                &self,
                _bytes: &[u8],
                _extension: &str,
                _at_s: f64,
            ) -> Result<crate::ports::AssetBytes, String> {
                Ok(crate::ports::AssetBytes {
                    bytes: b"jpeg".to_vec(),
                    mime: "image/jpeg".into(),
                })
            }
        }

        let gateway = Arc::new(Gateway::vision("冻结静帧，分类为 static_hold"));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(Frames {
            bytes: b"mp4-bytes".to_vec(),
            mime: "video/mp4".into(),
        }))
        .with_video_tools(Arc::new(Shots { fail: false }), Arc::new(Extractor));
        let out = ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": "判断制作方式",
                    "shots": true
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["shots"][0]["evidence"]["motion_hint"], "frozen");
        assert_eq!(out["shots"][0]["evidence"]["freeze_ratio"], 1.0);
        assert!(out["motion_evidence_error"].is_null());
        let requests = gateway.vision_requests.lock().unwrap();
        assert!(requests[0].prompt.contains("本地运动取证"));
        assert!(requests[0].prompt.contains("冻结帧对比例 100.0%"));
        assert!(requests[0].prompt.contains("禁止仅凭运动把它判为实拍"));
        assert!(requests[0].prompt.ends_with("【任务】\n判断制作方式"));

        let gateway = Arc::new(Gateway::vision("仅凭画面判断"));
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            cost_service(0.0, CostDecision::Approve).0,
        )
        .with_asset_source(Arc::new(Frames {
            bytes: b"mp4-bytes".to_vec(),
            mime: "video/mp4".into(),
        }))
        .with_video_tools(Arc::new(Shots { fail: true }), Arc::new(Extractor));
        let out = ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": "判断制作方式",
                    "shots": true
                }),
            ))
            .await
            .unwrap();
        assert!(out["shots"][0]["evidence"].is_null());
        assert!(out["motion_evidence_error"]
            .as_str()
            .unwrap()
            .contains("motion decoder failed"));
        let requests = gateway.vision_requests.lock().unwrap();
        assert!(requests[0].prompt.contains("运动取证不可用"));
        assert!(!requests[0].prompt.contains("motion decoder failed"));
    }

    #[tokio::test]
    async fn vision_shot_job_samples_and_rejects_non_video() {
        struct Shots(Vec<(f64, f64)>);
        impl crate::ports::ShotDetector for Shots {
            fn detect(
                &self,
                _bytes: &[u8],
                _extension: &str,
            ) -> Result<crate::ports::DetectedShots, String> {
                Ok(crate::ports::DetectedShots {
                    duration_s: 50.0,
                    shots: self.0.clone(),
                })
            }
        }
        struct Extractor;
        impl crate::ports::FrameExtractor for Extractor {
            fn extract(
                &self,
                _bytes: &[u8],
                _extension: &str,
                _at_s: f64,
            ) -> Result<crate::ports::AssetBytes, String> {
                Ok(crate::ports::AssetBytes {
                    bytes: b"jpeg".to_vec(),
                    mime: "image/jpeg".into(),
                })
            }
        }

        let gateway = Arc::new(Gateway::vision("描述"));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let sink = Arc::new(Sink::default());
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            sink,
            costs,
        )
        .with_asset_source(Arc::new(Frames {
            bytes: b"mp4-bytes".to_vec(),
            mime: "video/mp4",
        }))
        .with_video_tools(
            Arc::new(Shots((0..10).map(|i| (i as f64, i as f64 + 1.0)).collect())),
            Arc::new(Extractor),
        );
        let out = ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": "描述画面",
                    "shots": true,
                    "max_shots": 3
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["shot_count"], 3);
        assert_eq!(gateway.vision_requests.lock().unwrap().len(), 3);

        let image_ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            Arc::new(Gateway::vision("x")),
            Arc::new(Sink::default()),
            cost_service(0.0, CostDecision::Approve).0,
        )
        .with_asset_source(Arc::new(Frames {
            bytes: b"png".to_vec(),
            mime: "image/png",
        }))
        .with_video_tools(Arc::new(Shots(vec![(0.0, 1.0)])), Arc::new(Extractor));
        let error = image_ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": "描述画面",
                    "shots": true
                }),
            ))
            .await
            .unwrap_err();
        assert!(matches!(error, ExecutorError::Failed(message) if message.contains("视频")));
    }

    #[tokio::test]
    async fn review_auto_check_image_returns_structured_status() {
        let gateway = Arc::new(Gateway::vision(
            r#"{"verdict":"pass","summary":"画面合理","issues":[]}"#,
        ));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(Frames {
            bytes: b"png-bytes".to_vec(),
            mime: "image/png",
        }));

        let output = ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": REVIEW_CHECK_PROMPT,
                    "review_auto_check": true,
                    "review_session_id": AgentSessionId::new().to_string()
                }),
            ))
            .await
            .unwrap();

        assert_eq!(output["status"], "passed");
        assert_eq!(output["frames_checked"], 1);
        assert_eq!(output["summary"], "画面合理");
        assert_eq!(gateway.vision_requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn review_auto_check_video_samples_every_point_two_seconds() {
        struct Shots;
        impl crate::ports::ShotDetector for Shots {
            fn detect(
                &self,
                _bytes: &[u8],
                _extension: &str,
            ) -> Result<crate::ports::DetectedShots, String> {
                Ok(crate::ports::DetectedShots {
                    duration_s: 0.55,
                    shots: vec![(0.0, 0.55)],
                })
            }
        }
        #[derive(Default)]
        struct Extractor {
            times: Mutex<Vec<f64>>,
        }
        impl crate::ports::FrameExtractor for Extractor {
            fn extract(
                &self,
                _bytes: &[u8],
                _extension: &str,
                at_s: f64,
            ) -> Result<crate::ports::AssetBytes, String> {
                self.times.lock().unwrap().push(at_s);
                Ok(crate::ports::AssetBytes {
                    bytes: format!("frame-{at_s:.1}").into_bytes(),
                    mime: "image/jpeg".into(),
                })
            }
        }
        let gateway = Arc::new(Gateway::vision(
            r#"{"verdict":"pass","summary":"帧正常","issues":[]}"#,
        ));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let extractor = Arc::new(Extractor::default());
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(Frames {
            bytes: b"mp4-bytes".to_vec(),
            mime: "video/mp4",
        }))
        .with_video_tools(Arc::new(Shots), extractor.clone());

        let output = ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": REVIEW_CHECK_PROMPT,
                    "review_auto_check": true,
                    "review_session_id": AgentSessionId::new().to_string()
                }),
            ))
            .await
            .unwrap();

        assert_eq!(output["status"], "passed");
        assert_eq!(output["frames_checked"], 3);
        assert_eq!(output["sample_interval_s"], 0.2);
        assert_eq!(*extractor.times.lock().unwrap(), vec![0.0, 0.2, 0.4]);
        let requests = gateway.vision_requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[2].prompt.contains("0.4s"));
    }

    #[test]
    fn review_check_parser_preserves_issue_coordinates_and_time() {
        let parsed = parse_review_frame(
            Some(1.2),
            "```json\n{\"verdict\":\"needs_attention\",\"summary\":\"手部异常\",\
             \"issues\":[{\"severity\":\"high\",\"bbox\":[0.1,0.2,0.3,0.4],\
             \"problem\":\"六指\",\"suggestion\":\"重画手部\"}]}\n```",
        )
        .unwrap();
        assert_eq!(parsed["verdict"], "needs_attention");
        assert_eq!(parsed["issues"][0]["time_s"], 1.2);
        assert_eq!(parsed["issues"][0]["bbox"][0], 0.1);

        let invalid = parse_review_frame(None, "看起来还可以").unwrap();
        assert_eq!(invalid["verdict"], "needs_attention");
        assert!(invalid["summary"].as_str().unwrap().contains("可解析"));
    }

    #[tokio::test]
    async fn asr_job_uploads_audio_and_returns_transcript() {
        let gateway = Arc::new(Gateway::asr("第一句台词", 12.5));
        let (costs, _gate, ledger) = cost_service(0.0, CostDecision::Approve);
        let frames = Arc::new(Frames {
            bytes: b"wav-bytes".to_vec(),
            mime: "audio/wav",
        });
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(frames);
        let out = ex
            .execute(&job(
                JobKind::Asr,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "language": "zh",
                    "prompt": "短剧"
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["text"], "第一句台词");
        assert_eq!(out["segments"][0]["text"], "第一句台词");
        assert_eq!(out["usage"]["media_seconds"], 12.5);
        let requests = gateway.transcription_requests.lock().unwrap();
        assert_eq!(requests[0].bytes, b"wav-bytes");
        assert_eq!(requests[0].filename, "audio.wav");
        assert_eq!(requests[0].language.as_deref(), Some("zh"));
        assert!(ledger.usages.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn video_first_frame_is_encoded_into_media_options() {
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let frames = Arc::new(Frames {
            bytes: b"png-bytes".to_vec(),
            mime: "image/png",
        });
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            sink.clone(),
            costs,
        )
        .with_asset_source(frames);
        let out = ex
            .execute(&job(
                JobKind::Video,
                json!({
                    "prompt": media_prompt("推镜"),
                    "first_frame_asset_id": AssetId::new().to_string()
                }),
            ))
            .await
            .unwrap();
        assert!(out["asset_id"].as_str().is_some());
        let requests = gateway.media_requests.lock().unwrap();
        let encoded = requests[0].options["first_frame_image"].as_str().unwrap();
        let expected = base64::engine::general_purpose::STANDARD.encode(b"png-bytes");
        assert_eq!(encoded, format!("data:image/png;base64,{expected}"));
    }

    #[tokio::test]
    async fn non_image_first_frame_is_rejected() {
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let frames = Arc::new(Frames {
            bytes: b"wav".to_vec(),
            mime: "audio/wav",
        });
        let ex = executor(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway,
            Arc::new(Sink::default()),
        )
        .with_asset_source(frames);
        let error = ex
            .execute(&job(
                JobKind::Video,
                json!({
                    "prompt": media_prompt("推镜"),
                    "first_frame_asset_id": AssetId::new().to_string()
                }),
            ))
            .await
            .unwrap_err();
        assert!(matches!(error, ExecutorError::Failed(message) if message.contains("图片")));
    }

    #[tokio::test]
    async fn video_last_frame_is_encoded_into_media_options() {
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let frames = Arc::new(Frames {
            bytes: b"last-png".to_vec(),
            mime: "image/png",
        });
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            sink.clone(),
            costs,
        )
        .with_asset_source(frames);
        let out = ex
            .execute(&job(
                JobKind::Video,
                json!({
                    "prompt": media_prompt("定格"),
                    "last_frame_asset_id": AssetId::new().to_string()
                }),
            ))
            .await
            .unwrap();
        assert!(out["asset_id"].as_str().is_some());
        let requests = gateway.media_requests.lock().unwrap();
        let encoded = requests[0].options["last_frame_image"].as_str().unwrap();
        let expected = base64::engine::general_purpose::STANDARD.encode(b"last-png");
        assert_eq!(encoded, format!("data:image/png;base64,{expected}"));
        assert!(out["execution"]["references"]["last_frame_asset_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty()));
    }

    #[tokio::test]
    async fn video_asset_reference_extracts_last_or_first_frame() {
        struct VideoAssets(AssetId);
        impl crate::ports::AssetFileSource for VideoAssets {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                assert_eq!(id, self.0);
                Ok(crate::ports::AssetBytes {
                    bytes: b"video-bytes".to_vec(),
                    mime: "video/mp4".into(),
                })
            }
        }
        #[derive(Default)]
        struct VideoFrames {
            calls: Mutex<Vec<String>>,
        }
        impl crate::ports::FrameExtractor for VideoFrames {
            fn extract(
                &self,
                _bytes: &[u8],
                extension: &str,
                at_s: f64,
            ) -> Result<crate::ports::AssetBytes, String> {
                self.calls
                    .lock()
                    .unwrap()
                    .push(format!("{extension}@{at_s}"));
                Ok(crate::ports::AssetBytes {
                    bytes: b"first-frame".to_vec(),
                    mime: "image/jpeg".into(),
                })
            }
            fn extract_last(
                &self,
                _bytes: &[u8],
                extension: &str,
            ) -> Result<crate::ports::AssetBytes, String> {
                self.calls.lock().unwrap().push(format!("{extension}@last"));
                Ok(crate::ports::AssetBytes {
                    bytes: b"last-frame".to_vec(),
                    mime: "image/jpeg".into(),
                })
            }
        }

        let asset_id = AssetId::new();
        let frames = Arc::new(VideoFrames::default());
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            sink,
            costs,
        )
        .with_asset_source(Arc::new(VideoAssets(asset_id)))
        .with_video_tools(Arc::new(NoShotDetector), frames.clone());

        ex.execute(&job(
            JobKind::Video,
            json!({
                "prompt": media_prompt("下一个视频"),
                "first_frame_asset_id": asset_id.to_string()
            }),
        ))
        .await
        .unwrap();
        ex.execute(&job(
            JobKind::Video,
            json!({
                "prompt": media_prompt("上一个视频"),
                "last_frame_asset_id": asset_id.to_string()
            }),
        ))
        .await
        .unwrap();

        assert_eq!(
            *frames.calls.lock().unwrap(),
            vec!["mp4@last".to_string(), "mp4@0".to_string()]
        );
        let requests = gateway.media_requests.lock().unwrap();
        let expected_last = base64::engine::general_purpose::STANDARD.encode(b"last-frame");
        let expected_first = base64::engine::general_purpose::STANDARD.encode(b"first-frame");
        assert_eq!(
            requests[0].options["first_frame_image"],
            format!("data:image/jpeg;base64,{expected_last}")
        );
        assert_eq!(
            requests[1].options["last_frame_image"],
            format!("data:image/jpeg;base64,{expected_first}")
        );
    }

    #[tokio::test]
    async fn cloud_job_goes_through_cost_gate_and_records_usage() {
        let gateway = Arc::new(Gateway::text("cloud-text"));
        let sink = Arc::new(Sink::default());
        let (costs, gate, ledger) = cost_service(2.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            gateway.clone(),
            sink,
            costs,
        );
        let cloud_job = job(JobKind::Text, json!({"prompt": "云端"}));
        let job_id = cloud_job.id;
        let out = ex.execute(&cloud_job).await.unwrap();
        assert_eq!(out["text"], "cloud-text");
        assert_eq!(gate.asks.lock().unwrap().len(), 1);
        assert!(gate.asks.lock().unwrap()[0].summary.contains("text 作业"));
        {
            let usages = ledger.usages.lock().unwrap();
            assert_eq!(usages[0].subject, format!("job:{job_id}"));
            assert_eq!(usages[0].total, 2.0);
            assert_eq!(gateway.prompts.lock().unwrap().len(), 1);
        }
        // 真实用量回写到同一条记录（id 来自放行时创建的 usage）。
        {
            let updates = ledger.updates.lock().unwrap();
            assert_eq!(updates.len(), 1);
            assert_eq!(updates[0].0, ledger.usages.lock().unwrap()[0].id);
        }

        let (costs, gate, ledger) = cost_service(2.0, CostDecision::Cancel);
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            Arc::new(Gateway::text("should-not-run")),
            Arc::new(Sink::default()),
            costs,
        );
        assert!(matches!(
            ex.execute(&job(JobKind::Text, json!({"prompt": "取消"})))
                .await
                .unwrap_err(),
            ExecutorError::Unavailable(_)
        ));
        assert_eq!(gate.asks.lock().unwrap().len(), 1);
        assert!(ledger.usages.lock().unwrap().is_empty());
    }

    /// 云端调用失败（生产机实测 MiniMax 401）不能留下账：预记账必须作废。
    #[tokio::test]
    async fn failed_cloud_call_releases_the_charge() {
        let mut gateway = Gateway::text("x");
        gateway.chat = Err(GatewayError::Failed("invalid api key".into()));
        let (costs, _gate, ledger) = cost_service(3.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            Arc::new(gateway),
            Arc::new(Sink::default()),
            costs,
        );
        let error = ex
            .execute(&job(JobKind::Text, json!({"prompt": "云端失败"})))
            .await
            .unwrap_err();
        assert!(matches!(error, ExecutorError::Failed(_)));
        assert!(
            ledger.usages.lock().unwrap().is_empty(),
            "失败的调用不该记账"
        );
        assert!(ledger.updates.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn real_token_usage_is_settled_after_text_generation() {
        let mut gateway = Gateway::text("cloud-text");
        gateway.usage = crate::ports::UsageStats {
            prompt_tokens: 1200,
            completion_tokens: 300,
            ..crate::ports::UsageStats::default()
        };
        let (costs, _gate, ledger) = cost_service(2.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            Arc::new(gateway),
            Arc::new(Sink::default()),
            costs,
        );
        let out = ex
            .execute(&job(JobKind::Text, json!({"prompt": "云端"})))
            .await
            .unwrap();
        assert_eq!(out["usage"]["prompt_tokens"], 1200);
        assert_eq!(out["usage"]["completion_tokens"], 300);
        let updates = ledger.updates.lock().unwrap();
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].1.prompt_tokens, 1200);
        assert_eq!(updates[0].1.completion_tokens, 300);
        // TestEstimator 按 (1200+300)/1000 重算真实金额。
        assert_eq!(updates[0].1.actual_total, Some(1.5));
    }

    #[tokio::test]
    async fn cloud_job_over_budget_fails_before_gateway() {
        let (_, gate, ledger) = cost_service(60.0, CostDecision::Approve);
        let costs = Arc::new(CostService::new(
            Arc::new(TestEstimator {
                total: 60.0,
                threshold: 1.0,
            }),
            gate.clone(),
            ledger.clone(),
            BudgetPolicy::new(200.0, 20.0),
        ));
        let gateway = Arc::new(Gateway::text("should-not-run"));
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        );
        assert!(matches!(
            ex.execute(&job(JobKind::Text, json!({"prompt": "太贵"})))
                .await
                .unwrap_err(),
            ExecutorError::Failed(_)
        ));
        assert!(gate.asks.lock().unwrap().is_empty());
        assert!(gateway.prompts.lock().unwrap().is_empty());
        assert!(ledger.usages.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn missing_prompt_is_failed() {
        let gateway = Arc::new(Gateway::text("x"));
        let sink = Arc::new(Sink::default());
        let ex = executor(Some(route("http://127.0.0.1:8080/v1")), gateway, sink);
        assert!(matches!(
            ex.execute(&job(JobKind::Text, json!({})))
                .await
                .unwrap_err(),
            ExecutorError::Failed(_)
        ));
    }

    #[tokio::test]
    async fn prompt_request_is_compiled() {
        let gateway = Arc::new(Gateway::text("x"));
        let sink = Arc::new(Sink::default());
        let ex = executor(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            sink,
        );
        let out = ex
            .execute(&job(
                JobKind::Text,
                json!({
                    "prompt_request": {
                        "provider": "generic",
                        "language": "en",
                        "subject": "a cat"
                    }
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["text"], "x");
        assert!(gateway.prompts.lock().unwrap()[0].contains("a cat"));
    }

    #[test]
    fn rework_job_prioritizes_the_original_provider_and_model() {
        let input = json!({
            "provider": "ark",
            "model": "original-image-model"
        });
        let requirement = prefer_job_models(
            ModelRouteRequirement::for_kind(JobKind::Image)
                .with_model_order(vec!["fallback".into()]),
            &input,
        );
        assert_eq!(
            requirement.model_order,
            vec!["ark:original-image-model", "fallback"]
        );

        let mut fallback = route("https://api.example.com/v1");
        fallback.provider = "ark".into();
        fallback.model = "fallback".into();
        let mut original = route("https://api.example.com/v1");
        original.provider = "ark".into();
        original.model = "original-image-model".into();
        let ordered = prioritize_job_routes(vec![fallback.clone(), original], &input);
        assert_eq!(ordered[0].model, "original-image-model");

        // 只指定 provider 时优先该渠道；完全不指定时保持自动路由顺序。
        let mut minimax = fallback.clone();
        minimax.provider = "minimax".into();
        minimax.model = "MiniMax-H3".into();
        let ordered = prioritize_job_routes(
            vec![fallback.clone(), minimax.clone()],
            &json!({"provider": "minimax"}),
        );
        assert_eq!(ordered[0].provider, "minimax");
        let ordered = prioritize_job_routes(vec![fallback, minimax], &json!({}));
        assert_eq!(ordered[0].provider, "ark");
    }

    #[test]
    fn loopback_url_check() {
        assert!(is_loopback_url("http://127.0.0.1:8080/v1"));
        assert!(is_loopback_url("http://localhost:8080/v1"));
        assert!(is_loopback_url("http://[::1]:8080/v1"));
        assert!(!is_loopback_url("https://api.example.com/v1"));
        assert!(!is_loopback_url("not a url"));
    }
    struct RoleRoutes {
        image: ModelRoute,
        text: ModelRoute,
        vision: ModelRoute,
    }

    impl ModelRouteResolver for RoleRoutes {
        fn resolve(
            &self,
            _project_id: ProjectId,
            kind: JobKind,
        ) -> Result<Option<ModelRoute>, String> {
            Ok(Some(match kind {
                JobKind::Text => self.text.clone(),
                JobKind::Vision => self.vision.clone(),
                _ => self.image.clone(),
            }))
        }
    }

    struct BriefGateway {
        chat: Result<String, GatewayError>,
        vision: Result<crate::ports::VisionResult, GatewayError>,
        chat_prompts: Mutex<Vec<String>>,
        vision_requests: Mutex<Vec<crate::ports::VisionRequest>>,
        edit_requests: Mutex<Vec<crate::ports::ImageEditRequest>>,
    }

    #[async_trait]
    impl crate::ports::ModelGateway for BriefGateway {
        async fn chat(
            &self,
            _route: &ModelRoute,
            prompt: &str,
            _max_tokens: u64,
        ) -> Result<String, GatewayError> {
            self.chat_prompts.lock().unwrap().push(prompt.to_string());
            self.chat.clone()
        }
        async fn media(
            &self,
            _route: &ModelRoute,
            _request: &crate::ports::MediaRequest,
        ) -> Result<GeneratedMedia, GatewayError> {
            Ok(GeneratedMedia {
                bytes: b"edited-png".to_vec(),
                mime: "image/png".into(),
                usage: crate::ports::UsageStats::default(),
            })
        }
        async fn edit_image(
            &self,
            _route: &ModelRoute,
            request: &crate::ports::ImageEditRequest,
        ) -> Result<GeneratedMedia, GatewayError> {
            self.edit_requests.lock().unwrap().push(request.clone());
            Ok(GeneratedMedia {
                bytes: b"edited-png".to_vec(),
                mime: "image/png".into(),
                usage: crate::ports::UsageStats::default(),
            })
        }
        async fn vision(
            &self,
            _route: &ModelRoute,
            request: &crate::ports::VisionRequest,
        ) -> Result<crate::ports::VisionResult, GatewayError> {
            self.vision_requests.lock().unwrap().push(request.clone());
            self.vision.clone()
        }
    }

    struct VisualBase(AssetId);
    impl crate::ports::AssetFileSource for VisualBase {
        fn read(&self, id: AssetId) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
            assert_eq!(id, self.0);
            Ok(crate::ports::AssetBytes {
                bytes: b"base-png".to_vec(),
                mime: "image/png".into(),
            })
        }
    }

    fn brief_executor(base: AssetId, gateway: Arc<BriefGateway>) -> (ModelExecutor, ProjectId) {
        let project_id = ProjectId::new();
        let mut image = route("http://127.0.0.1:9001/v1");
        image.model = "test-image".into();
        let mut text = route("http://127.0.0.1:9002/v1");
        text.provider = "deepseek".into();
        text.model = "deepseek-chat".into();
        let mut vision = route("http://127.0.0.1:9003/v1");
        vision.model = "test-vision".into();
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(
            Arc::new(RoleRoutes {
                image,
                text,
                vision,
            }),
            gateway,
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(VisualBase(base)));
        (ex, project_id)
    }

    #[tokio::test]
    async fn image_edit_prompt_optimization_uses_vision_brief_from_base_image() {
        let base = AssetId::new();
        let gateway = Arc::new(BriefGateway {
            chat: Ok(
                "把深色风衣换成红色羽绒服，女孩穿红色羽绒服站在雨夜天台，保持人物身份、姿势和构图与底图一致。"
                    .into(),
            ),
            vision: Ok(crate::ports::VisionResult {
                text: "可见一位黑色长发女性，身穿深色风衣，侧身回头，背景是夜晚城市街头和冷蓝霓虹。".into(),
                usage: crate::ports::UsageStats {
                    prompt_tokens: 80,
                    completion_tokens: 40,
                    ..crate::ports::UsageStats::default()
                },
            }),
            chat_prompts: Mutex::new(Vec::new()),
            vision_requests: Mutex::new(Vec::new()),
            edit_requests: Mutex::new(Vec::new()),
        });
        let (ex, project_id) = brief_executor(base, gateway.clone());
        let mut job = Job::new(
            JobId::new(),
            project_id,
            JobKind::Image,
            json!({
                "prompt": "把深色风衣换成红色羽绒服",
                "asset_id": base.to_string(),
                "ai_refine": true,
                "ai_refine_rounds": 1,
                "width": 512,
                "height": 512
            }),
        )
        .unwrap();
        job.project_id = project_id;
        let out = ex.execute(&job).await.unwrap();

        let vision_requests = gateway.vision_requests.lock().unwrap();
        assert_eq!(vision_requests.len(), 1);
        assert_eq!(vision_requests[0].bytes, b"base-png");
        assert!(vision_requests[0].prompt.contains("待编辑底图"));
        assert!(vision_requests[0].prompt.contains("红色羽绒服"));
        assert!(vision_requests[0].prompt.contains("年龄阶段"));
        assert!(vision_requests[0].prompt.contains("侧重点"));
        assert!(vision_requests[0].prompt.contains("尽量详细"));
        let chat_prompts = gateway.chat_prompts.lock().unwrap();
        assert_eq!(chat_prompts.len(), 1);
        assert!(chat_prompts[0].contains("参考图视觉简报"));
        assert!(chat_prompts[0].contains("身穿深色风衣"));
        assert!(chat_prompts[0].contains("简报是底图事实依据"));
        assert!(chat_prompts[0].contains("人物与人脸一致性"));
        assert!(chat_prompts[0].contains("都不等于换脸"));
        assert!(chat_prompts[0].contains("年龄阶段与年龄感"));
        assert!(chat_prompts[0].contains("更老或更年轻"));
        assert!(!chat_prompts[0].contains("你看不到底图"));
        assert_eq!(out["ai_refine"]["visual_brief"]["used"], true);
        assert_eq!(out["ai_refine"]["visual_brief"]["model"], "test-vision");
        assert_eq!(
            out["ai_refine"]["visual_brief"]["images"][0]["label"],
            "图1"
        );
        assert!(out["ai_refine"]["visual_brief"]["text"]
            .as_str()
            .unwrap()
            .contains("身穿深色风衣"));
        assert_eq!(out["ai_refine"]["visual_brief"]["prompt_tokens"], 80);
        assert_eq!(out["ai_refine"]["visual_brief"]["completion_tokens"], 40);
    }

    #[tokio::test]
    async fn image_edit_visual_brief_failure_falls_back_to_text_only_optimization() {
        let base = AssetId::new();
        let gateway = Arc::new(BriefGateway {
            chat: Ok("把深色风衣换成红色羽绒服，保持人物身份、姿势和构图与底图一致。".into()),
            vision: Err(GatewayError::Failed("vision timeout".into())),
            chat_prompts: Mutex::new(Vec::new()),
            vision_requests: Mutex::new(Vec::new()),
            edit_requests: Mutex::new(Vec::new()),
        });
        let (ex, project_id) = brief_executor(base, gateway.clone());
        let job = Job::new(
            JobId::new(),
            project_id,
            JobKind::Image,
            json!({
                "prompt": "把深色风衣换成红色羽绒服",
                "asset_id": base.to_string(),
                "ai_refine": true,
                "ai_refine_rounds": 1,
                "width": 512,
                "height": 512
            }),
        )
        .unwrap();
        let out = ex.execute(&job).await.unwrap();
        assert_eq!(out["ai_refine"]["rounds"], 1);
        assert_eq!(out["ai_refine"]["visual_brief"]["used"], false);
        assert!(out["ai_refine"]["visual_brief"]["reason"]
            .as_str()
            .unwrap()
            .contains("vision timeout"));
        let chat_prompts = gateway.chat_prompts.lock().unwrap();
        assert_eq!(chat_prompts.len(), 1);
        assert!(chat_prompts[0].contains("你看不到底图"));
        assert!(!chat_prompts[0].contains("参考图视觉简报"));
    }

    #[test]
    fn media_input_converts_canonical_aspect_ratio_to_dimensions() {
        let video = media_input(&json!({"aspect_ratio": "9:16"}), JobKind::Video);
        assert_eq!((video.width, video.height), (720, 1280));
        let landscape = media_input(&json!({"aspect_ratio": "16:9"}), JobKind::Video);
        assert_eq!((landscape.width, landscape.height), (1280, 720));
        let square = media_input(&json!({"aspect_ratio": "1:1"}), JobKind::Video);
        assert_eq!((square.width, square.height), (720, 720));

        let image = media_input(&json!({"aspect_ratio": "16:9"}), JobKind::Image);
        assert_eq!((image.width, image.height), (1360, 768));
        let portrait = media_input(&json!({"aspect_ratio": "9:16"}), JobKind::Image);
        assert_eq!((portrait.width, portrait.height), (768, 1360));

        // 显式宽高优先；只给一边时按画幅推导另一边。
        let explicit = media_input(
            &json!({"width": 1024, "height": 1024, "aspect_ratio": "9:16"}),
            JobKind::Image,
        );
        assert_eq!((explicit.width, explicit.height), (1024, 1024));
        let derived = media_input(
            &json!({"width": 1280, "aspect_ratio": "9:16"}),
            JobKind::Video,
        );
        assert_eq!(derived.width, 1280);
        assert_eq!(derived.height, 2276);
    }
}
