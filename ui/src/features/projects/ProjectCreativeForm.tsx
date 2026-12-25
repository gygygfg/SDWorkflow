import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import {
	charactersApi,
	charactersQueryKey,
} from "../../shared/api/characters";
import { stylesApi, stylesQueryKey } from "../../shared/api/styles";
import type { ProjectCreative } from "../../shared/api/types";
import { CharacterThumb } from "../characters/CharacterPanel";
import { ResourcePickerDialog } from "../resources/ResourcePickerDialog";
import {
	SelectedStyleCard,
	stylePickerItems,
} from "../styles/stylePickerItems";

export const EMPTY_PROJECT_CREATIVE: ProjectCreative = {
	genre: "",
	logline: "",
	premise: "",
	theme: "",
	tone: "",
	audience: "",
	era: "",
	region: "",
	world_rules: "",
	visual_style_id: "",
	visual_style: "",
	color_palette: "",
	lighting: "",
	camera_language: "",
	composition: "",
	texture: "",
	aspect_ratio: "16:9",
	pacing: "",
	target_duration: "",
	language: "中文",
	structure: "",
	mood_curve: "",
	conflict: "",
	character_ids: [],
	cast: "",
	scenes: [],
	props: "",
	costume: "",
	sound: "",
	dialogue_style: "",
	references: "",
	constraints: "",
	negative: "",
	notes: "",
	keywords: [],
};

type TextKey =
	| "premise"
	| "theme"
	| "tone"
	| "audience"
	| "era"
	| "region"
	| "world_rules"
	| "color_palette"
	| "lighting"
	| "camera_language"
	| "composition"
	| "texture"
	| "pacing"
	| "target_duration"
	| "language"
	| "structure"
	| "mood_curve"
	| "conflict"
	| "props"
	| "costume"
	| "sound"
	| "dialogue_style"
	| "references"
	| "constraints"
	| "negative"
	| "notes";

type PresetKey = TextKey | "aspect_ratio";

const CREATIVE_PRESETS: Partial<
	Record<PresetKey, readonly string[]>
> = {
	aspect_ratio: ["16:9", "9:16", "1:1", "4:3", "3:4", "21:9"],
	language: ["中文", "English", "中英混排", "粤语", "方言"],
	tone: ["冷峻", "悬疑", "温暖", "热血", "轻松幽默", "治愈", "史诗", "荒诞"],
	audience: ["全年龄", "儿童", "青少年", "青年", "成人向"],
	era: ["现代", "近未来", "赛博未来", "民国", "近现代", "架空古代"],
	pacing: ["快节奏", "中节奏", "慢燃", "每 6 秒一个钩子"],
	structure: ["三幕式", "单元剧", "双线", "倒叙", "环形"],
	target_duration: ["15 秒", "30 秒", "60 秒", "3 分钟", "5 分钟"],
	color_palette: [
		"冷蓝青橙",
		"低饱和电影感",
		"高对比霓虹",
		"暖金复古",
		"黑白灰",
	],
	lighting: ["自然光", "侧逆光", "霓虹", "低调高反差", "柔和漫射"],
	camera_language: [
		"固定机位",
		"手持跟拍",
		"长镜头",
		"低机位仰拍",
		"高机位俯拍",
		"浅景深特写",
	],
	composition: ["三分法", "中心构图", "对称构图", "框中框", "留白"],
	texture: ["写实", "胶片颗粒", "湿润反光", "磨砂金属", "手绘质感"],
	sound: ["电影配乐", "环境声", "低频氛围", "轻快节奏", "静默留白"],
	dialogue_style: ["短句克制", "自然口语", "文学化", "冷幽默", "热血直白"],
};

const MORE_FIELDS: {
	key: TextKey;
	label: string;
	placeholder?: string;
	textarea?: boolean;
}[] = [
	{
		key: "premise",
		label: "故事前提",
		textarea: true,
		placeholder: "主角是谁、想要什么、阻碍是什么",
	},
	{ key: "theme", label: "核心主题", placeholder: "例如：记忆与身份" },
	{ key: "tone", label: "情绪基调", placeholder: "冷峻 / 温暖 / 荒诞 / 热血" },
	{
		key: "audience",
		label: "目标受众",
		placeholder: "例如：18–35 岁悬疑短剧观众",
	},
	{ key: "era", label: "时代", placeholder: "近未来 / 民国 / 架空古代" },
	{ key: "region", label: "地域与文化", placeholder: "城市、方言、文化符号" },
	{
		key: "world_rules",
		label: "世界观规则",
		textarea: true,
		placeholder: "这个世界能做什么、不能做什么",
	},
	{
		key: "conflict",
		label: "核心冲突",
		textarea: true,
		placeholder: "人与环境/反派/自我的冲突",
	},
	{
		key: "structure",
		label: "叙事结构",
		placeholder: "三幕 / 倒叙 / 单元剧 / 双线",
	},
	{
		key: "mood_curve",
		label: "情绪曲线",
		placeholder: "压抑 → 试探 → 爆发 → 余韵",
	},
	{
		key: "pacing",
		label: "叙事节奏",
		placeholder: "快切 / 慢燃 / 每 6 秒一个钩子",
	},
	{
		key: "target_duration",
		label: "目标时长",
		placeholder: "例如：60 秒短剧 / 3 分钟概念片",
	},
	{ key: "language", label: "台词语言", placeholder: "中文 / 中英混排 / 方言" },
	{
		key: "color_palette",
		label: "色彩基调",
		placeholder: "青蓝、琥珀、暗红；高对比冷调",
	},
	{
		key: "lighting",
		label: "光线氛围",
		placeholder: "侧逆光、霓虹反射、雨雾漫射",
	},
	{
		key: "camera_language",
		label: "镜头语言",
		placeholder: "低机位跟拍、浅景深、长镜头",
	},
	{
		key: "composition",
		label: "构图偏好",
		placeholder: "中心构图 / 留白 / 框中框 / 三分法",
	},
	{
		key: "texture",
		label: "材质质感",
		placeholder: "湿润柏油、金属反光、胶片颗粒",
	},
	{
		key: "props",
		label: "关键道具",
		placeholder: "旧怀表、破损录音带、红色雨伞",
	},
	{
		key: "costume",
		label: "服装造型",
		placeholder: "黑色长风衣、银发、左眉疤痕",
	},
	{
		key: "sound",
		label: "声音与配乐",
		placeholder: "低频 synth、雨声、心跳、留白",
	},
	{
		key: "dialogue_style",
		label: "台词风格",
		placeholder: "短句、克制、潜台词多",
	},
	{
		key: "references",
		label: "参考作品/视觉参考",
		textarea: true,
		placeholder: "作品、摄影、绘画、电影参考",
	},
	{
		key: "constraints",
		label: "必须遵守",
		textarea: true,
		placeholder: "一致性、不能出现的内容、审核边界",
	},
	{
		key: "negative",
		label: "避免/禁止",
		textarea: true,
		placeholder: "不要卡通化、不要文字、不要过曝",
	},
	{ key: "notes", label: "补充说明", textarea: true },
];

type PresetFieldProps = {
	fieldKey: PresetKey;
	label: string;
	value: string;
	presets: readonly string[];
	customSelected: boolean;
	onSelect: (next: string) => void;
	onChange: (next: string) => void;
	wide?: boolean;
	placeholder?: string;
};

function PresetField({
	fieldKey,
	label,
	value,
	presets,
	customSelected,
	onSelect,
	onChange,
	wide = false,
	placeholder = "输入自定义值",
}: PresetFieldProps) {
	const isPreset = presets.includes(value);
	const custom = !isPreset && (value !== "" || customSelected);
	const selectValue = isPreset ? value : custom ? "__custom__" : "";
	const id = `creative-field-${fieldKey}`;

	return (
		<label
			htmlFor={id}
			className={`prompt-field${wide ? " wide" : ""}`}
		>
			{label}
			<select
				id={id}
				data-testid={id}
				value={selectValue}
				onChange={(event) => onSelect(event.target.value)}
			>
				<option value="">未设置</option>
				{presets.map((preset) => (
					<option key={preset} value={preset}>
						{preset}
					</option>
				))}
				<option value="__custom__">自定义…</option>
			</select>
			{custom ? (
				<input
					data-testid={`${id}-custom`}
					value={value}
					onChange={(event) => onChange(event.target.value)}
					placeholder={placeholder}
				/>
			) : null}
		</label>
	);
}

type Props = {
	value: ProjectCreative;
	onChange: (next: ProjectCreative) => void;
	projectId?: string | null;
	compact?: boolean;
};

export function ProjectCreativeForm({
	value,
	onChange,
	projectId,
	compact = false,
}: Props) {
	const patch = <K extends keyof ProjectCreative>(
		key: K,
		next: ProjectCreative[K],
	) => onChange({ ...value, [key]: next });
	const [customPresetFields, setCustomPresetFields] = useState<Set<string>>(
		() => new Set(),
	);

	const selectPreset = (key: PresetKey, next: string) => {
		const presets = CREATIVE_PRESETS[key];
		if (!presets) return;
		if (next === "__custom__") {
			setCustomPresetFields((current) => {
				const updated = new Set(current);
				updated.add(key);
				return updated;
			});
			if (presets.includes(value[key] ?? "")) {
				patch(key, "");
			}
			return;
		}
		setCustomPresetFields((current) => {
			if (!current.has(key)) return current;
			const updated = new Set(current);
			updated.delete(key);
			return updated;
		});
		patch(key, next);
	};

	const styles = useQuery({
		queryKey: stylesQueryKey(projectId, projectId ? "project" : "global"),
		queryFn: () =>
			stylesApi.list(projectId ?? null, projectId ? "project" : "global"),
	});
	const openStylePicker = () => {
		setPicker("style");
		void styles.refetch();
	};
	const characters = useQuery({
		queryKey: charactersQueryKey(
			projectId,
			projectId ? "project" : "global",
		),
		queryFn: () =>
			charactersApi.listLibrary(
				projectId
					? { scope: "project", project_id: projectId }
					: { scope: "global" },
			),
	});
	const openCharacterPicker = () => {
		setPicker("characters");
		void characters.refetch();
	};
	const styleRows = styles.data?.data ?? [];
	const characterRows = characters.data?.data ?? [];
	const selectedStyleId = value.visual_style_id ?? "";
	const selectedCharacters = value.character_ids ?? [];
	const sceneText = (value.scenes ?? []).join("\n");
	const [picker, setPicker] = useState<"style" | "characters" | null>(null);
	const selectedStyle = styleRows.find((card) => card.id === selectedStyleId);
	const selectedCharacterCards = characterRows.filter((card) =>
		selectedCharacters.includes(card.id),
	);

	return (
		<div className={compact ? "creative-form compact" : "creative-form"}>
			<div className="creative-section-title">
				<span>项目创作脚手架</span>
				<span className="muted">
					画风、人物、场景和生成约束会自动进入提示词
				</span>
			</div>

			<div className="creative-style-block">
				<div className="creative-label-row">
					<strong>画风图片</strong>
					<span className="muted">通过独立弹窗选择，点击卡片不会直接切换</span>
				</div>
				<div
					className="resource-selection-box"
					data-guide-id="creative-style-grid"
				>
					<SelectedStyleCard
						card={selectedStyle}
						emptyText="还没有选择风格卡"
					/>
					<div className="resource-selection-actions">
						<button
							type="button"
							className="ghost small"
							data-guide-id="creative-style-select"
							data-testid="creative-pick-style"
							onClick={openStylePicker}
						>
							选择风格卡
						</button>
						{selectedStyleId ? (
							<button
								type="button"
								className="ghost small"
								onClick={() => patch("visual_style_id", "")}
							>
								不使用风格卡
							</button>
						) : null}
					</div>
				</div>
				<label className="prompt-field">
					自定义画风
					<textarea
						rows={compact ? 2 : 3}
						data-testid="creative-visual-style"
						value={value.visual_style ?? ""}
						onChange={(event) => patch("visual_style", event.target.value)}
						placeholder="例如：冷蓝霓虹、湿润反光、电影级浅景深、低饱和青橙对比"
					/>
				</label>
			</div>

			<div className="creative-grid">
				<label className="prompt-field">
					题材/类型
					<input
						data-testid="creative-genre"
						value={value.genre ?? ""}
						onChange={(event) => patch("genre", event.target.value)}
						placeholder="赛博悬疑 / 古风甜宠 / 都市奇幻"
					/>
				</label>
				<PresetField
					fieldKey="aspect_ratio"
					label="默认画幅"
					value={value.aspect_ratio ?? ""}
					presets={CREATIVE_PRESETS.aspect_ratio ?? []}
					customSelected={customPresetFields.has("aspect_ratio")}
					onSelect={(next) => selectPreset("aspect_ratio", next)}
					onChange={(next) => patch("aspect_ratio", next)}
					placeholder="例如 2.35:1，或输入 W:H"
				/>
			</div>
			<label className="prompt-field">
				一句话故事
				<input
					data-testid="creative-logline"
					value={value.logline ?? ""}
					onChange={(event) => patch("logline", event.target.value)}
					placeholder="失忆侦探在雨夜追查自己的过去"
				/>
			</label>

			<div className="creative-subsection">
				<div className="creative-label-row">
					<strong>主要人物</strong>
					<span className="muted">
						已选 {selectedCharacters.length} 人 · 从弹窗多选角色卡
					</span>
				</div>
				<div className="resource-selection-box">
					<div className="resource-selected-list">
						{selectedCharacterCards.map((card) => (
							<span key={card.id} className="resource-selected-chip">
								{card.name}
							</span>
						))}
						{selectedCharacterCards.length === 0 ? (
							<span className="muted">还没有选择角色卡</span>
						) : null}
					</div>
					<div className="resource-selection-actions">
						<button
							type="button"
							className="ghost small"
							data-testid="creative-pick-characters"
							onClick={openCharacterPicker}
						>
							选择角色卡
						</button>
						{selectedCharacters.length > 0 ? (
							<button
								type="button"
								className="ghost small"
								onClick={() => patch("character_ids", [])}
							>
								清空
							</button>
						) : null}
					</div>
				</div>
				<label className="prompt-field">
					额外人物、关系与人物弧光
					<textarea
						rows={compact ? 2 : 3}
						value={value.cast ?? ""}
						onChange={(event) => patch("cast", event.target.value)}
						placeholder="例如：林昭是失忆侦探；沈雾是唯一相信他的人；两人从互相试探到并肩"
					/>
				</label>
			</div>

			<label className="prompt-field">
				场景清单（每行一个：名称｜时间/地点｜氛围与关键物）
				<textarea
					rows={compact ? 3 : 4}
					value={sceneText}
					onChange={(event) =>
						patch(
							"scenes",
							event.target.value
								.split("\n")
								.map((item) => item.trim())
								.filter(Boolean),
						)
					}
					placeholder={
						"雨夜天台｜凌晨｜霓虹积水、风声、远处警笛\n霓虹地下通道｜夜晚｜潮湿墙面、旧海报、闪烁灯箱"
					}
				/>
			</label>

			<div className="creative-more">
				<div className="creative-section-title">
					<span data-testid="creative-more-title">完整创作与辅助配置</span>
					<span className="muted">
						世界观、镜头、光影、声音、限制等 {MORE_FIELDS.length + 1} 项
					</span>
				</div>
				<div className="creative-grid">
					{MORE_FIELDS.map((field) => {
						const presets = CREATIVE_PRESETS[field.key];
						if (!field.textarea && presets) {
							return (
								<PresetField
									key={field.key}
									fieldKey={field.key}
									label={field.label}
									value={(value[field.key] as string | undefined) ?? ""}
									presets={presets}
									customSelected={customPresetFields.has(field.key)}
									onSelect={(next) => selectPreset(field.key, next)}
									onChange={(next) => patch(field.key, next)}
									placeholder={field.placeholder}
								/>
							);
						}
						return (
							<label
								key={field.key}
								htmlFor={`creative-field-${field.key}`}
								className={`prompt-field${field.textarea ? " wide" : ""}`}
							>
								{field.label}
								{field.textarea ? (
									<textarea
										id={`creative-field-${field.key}`}
										data-testid={`creative-field-${field.key}`}
										rows={2}
										value={(value[field.key] as string | undefined) ?? ""}
										onChange={(event) => patch(field.key, event.target.value)}
										placeholder={field.placeholder}
									/>
								) : (
									<input
										id={`creative-field-${field.key}`}
										data-testid={`creative-field-${field.key}`}
										value={(value[field.key] as string | undefined) ?? ""}
										onChange={(event) => patch(field.key, event.target.value)}
										placeholder={field.placeholder}
									/>
								)}
							</label>
						);
					})}
					<label className="prompt-field wide">
						关键词（逗号分隔）
						<input
							value={(value.keywords ?? []).join(", ")}
							onChange={(event) =>
								patch(
									"keywords",
									event.target.value
										.split(/[,，\n]/)
										.map((item) => item.trim())
										.filter(Boolean),
								)
							}
							placeholder="雨夜, 悬疑, 霓虹, 失忆"
						/>
					</label>
				</div>
			</div>
			<ResourcePickerDialog
				open={picker === "style"}
				title="选择风格卡"
				items={stylePickerItems(styleRows)}
				selectedIds={selectedStyleId ? [selectedStyleId] : []}
				emptyText="还没有风格卡，可在配置 → 风格卡新增。"
				onClose={() => setPicker(null)}
				onUse={(id) => {
					patch("visual_style_id", id);
					setPicker(null);
				}}
				onConfirm={(ids) => {
					patch("visual_style_id", ids[0] ?? "");
					setPicker(null);
				}}
			/>
			<ResourcePickerDialog
				open={picker === "characters"}
				title="选择角色卡"
				items={characterRows.map((card) => ({
					id: card.id,
					name: card.name,
					description: card.appearance || card.wardrobe,
					meta: [
						card.has_thumbnail ? "有真实缩略图" : "",
						(card.turnaround_asset_ids?.length ?? 0) > 0
							? `${card.turnaround_asset_ids.length} 张三视图`
							: "",
					]
						.filter(Boolean)
						.join(" · "),
					visual: (
						<CharacterThumb card={card} className="resource-picker-thumb" />
					),
				}))}
				selectedIds={selectedCharacters}
				multiple
				emptyText="还没有角色卡，可在配置 → 角色卡新增。"
				onClose={() => setPicker(null)}
				onConfirm={(ids) => {
					patch("character_ids", ids);
					setPicker(null);
				}}
			/>
		</div>
	);
}
