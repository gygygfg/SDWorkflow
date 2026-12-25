import { useQuery } from "@tanstack/react-query";

import {
	charactersApi,
	charactersQueryKey,
} from "../../shared/api/characters";
import { stylesApi, stylesQueryKey } from "../../shared/api/styles";
import type { ProjectCreative } from "../../shared/api/types";
import { CharacterThumb } from "../characters/CharacterPanel";
import { StyleThumb } from "../styles/StyleThumb";

type PreviewField = {
	key: keyof ProjectCreative;
	label: string;
	wide?: boolean;
};

const STORY_FIELDS: PreviewField[] = [
	{ key: "genre", label: "题材/类型" },
	{ key: "aspect_ratio", label: "默认画幅" },
	{ key: "logline", label: "一句话故事", wide: true },
	{ key: "premise", label: "故事前提", wide: true },
	{ key: "theme", label: "核心主题" },
	{ key: "tone", label: "情绪基调" },
	{ key: "audience", label: "目标受众" },
	{ key: "era", label: "时代" },
	{ key: "region", label: "地域与文化" },
	{ key: "world_rules", label: "世界观规则", wide: true },
	{ key: "conflict", label: "核心冲突", wide: true },
	{ key: "structure", label: "叙事结构" },
	{ key: "mood_curve", label: "情绪曲线" },
	{ key: "pacing", label: "叙事节奏" },
	{ key: "target_duration", label: "目标时长" },
	{ key: "language", label: "台词语言" },
];

const VISUAL_FIELDS: PreviewField[] = [
	{ key: "color_palette", label: "色彩基调", wide: true },
	{ key: "lighting", label: "光线氛围", wide: true },
	{ key: "camera_language", label: "镜头语言", wide: true },
	{ key: "composition", label: "构图偏好" },
	{ key: "texture", label: "材质质感" },
];

const CHARACTER_FIELDS: PreviewField[] = [
	{ key: "cast", label: "人物关系与弧光", wide: true },
	{ key: "props", label: "关键道具" },
	{ key: "costume", label: "服装造型" },
	{ key: "sound", label: "声音与配乐", wide: true },
	{ key: "dialogue_style", label: "台词风格", wide: true },
];

const CONSTRAINT_FIELDS: PreviewField[] = [
	{ key: "references", label: "参考作品/视觉参考", wide: true },
	{ key: "constraints", label: "必须遵守", wide: true },
	{ key: "negative", label: "避免/禁止", wide: true },
	{ key: "notes", label: "补充说明", wide: true },
];

const GROUPS = [
	{ id: "story", title: "故事与题材", fields: STORY_FIELDS },
	{ id: "visual", title: "画面与镜头", fields: VISUAL_FIELDS },
	{ id: "characters", title: "人物与声音", fields: CHARACTER_FIELDS },
	{ id: "constraints", title: "参考与约束", fields: CONSTRAINT_FIELDS },
];

function textValue(
	creative: ProjectCreative,
	key: keyof ProjectCreative,
): string {
	const value = creative[key];
	if (typeof value !== "string") return "";
	const trimmed = value.trim();
	if (!trimmed) return "";
	if (key === "aspect_ratio" && trimmed === "16:9") return "";
	if (key === "language" && (trimmed === "中文" || trimmed === "zh")) return "";
	return trimmed;
}

export function ProjectCreativePreview({
	projectId,
	creative,
}: {
	projectId: string;
	creative: ProjectCreative;
}) {
	const styleId = creative.visual_style_id?.trim() ?? "";
	const characterIds = creative.character_ids ?? [];
	const styles = useQuery({
		queryKey: stylesQueryKey(projectId, "project"),
		enabled: Boolean(styleId),
		queryFn: () => stylesApi.list(projectId, "project"),
	});
	const characters = useQuery({
		queryKey: charactersQueryKey(projectId, "project"),
		enabled: characterIds.length > 0,
		queryFn: () =>
			charactersApi.listLibrary({
				scope: "project",
				project_id: projectId,
			}),
	});
	const selectedStyle = (styles.data?.data ?? []).find(
		(card) => card.id === styleId,
	);
	const selectedCharacters = (characters.data?.data ?? []).filter((card) =>
		characterIds.includes(card.id),
	);
	const customStyle = creative.visual_style?.trim() ?? "";
	const scenes = creative.scenes ?? [];
	const keywords = creative.keywords ?? [];
	const filledCount =
		GROUPS.flatMap((group) => group.fields).filter((field) =>
			textValue(creative, field.key),
		).length +
		Number(Boolean(styleId)) +
		Number(Boolean(customStyle)) +
		characterIds.length +
		scenes.length +
		keywords.length;
	const hasVisual = Boolean(styleId || customStyle || characterIds.length > 0);

	return (
		<section
			className="panel content-preview-card creative-content-preview"
			data-testid="creative-content-preview"
		>
			<header className="content-preview-head">
				<div className="content-preview-title">
					<strong>内容预览</strong>
					<span className="muted">项目设定</span>
				</div>
				<span className="badge">{filledCount} 项</span>
			</header>

			{filledCount === 0 ? (
				<div
					className="content-preview-empty"
					data-testid="creative-preview-empty"
				>
					<strong>暂无项目设定</strong>
					<span className="muted">当前工程还没有可预览的创作内容</span>
				</div>
			) : (
				<>
					{hasVisual ? (
						<div className="content-preview-visual">
							{styleId || customStyle ? (
								<div className="content-preview-style">
									{selectedStyle ? (
										<StyleThumb
											card={selectedStyle}
											className="content-preview-style-thumb"
											alt={`${selectedStyle.name} 风格缩略图`}
										/>
									) : null}
									<div className="content-preview-style-copy">
										{styleId ? (
											<>
												<span className="content-preview-kicker">风格卡</span>
												<strong>{selectedStyle?.name ?? styleId}</strong>
												{selectedStyle?.summary ? (
													<span className="muted">{selectedStyle.summary}</span>
												) : null}
											</>
										) : null}
										{customStyle ? (
											<>
												<span className="content-preview-kicker">
													自定义画风
												</span>
												<span className="content-preview-value">
													{customStyle}
												</span>
											</>
										) : null}
									</div>
								</div>
							) : null}

							{characterIds.length > 0 ? (
								<div className="content-preview-characters">
									<span className="content-preview-kicker">角色卡</span>
									<div className="content-preview-character-list">
										{selectedCharacters.length > 0
											? selectedCharacters.map((card) => (
													<span
														key={card.id}
														className="content-preview-character"
														data-testid={`creative-preview-character-${card.id}`}
													>
														<CharacterThumb
															card={card}
															className="content-preview-character-thumb"
														/>
														<span>{card.name}</span>
													</span>
												))
											: characterIds.map((id) => (
													<span key={id} className="content-preview-character">
														<span>{id}</span>
													</span>
												))}
									</div>
								</div>
							) : null}
						</div>
					) : null}

					{GROUPS.map((group) => {
						const rows = group.fields
							.map((field) => ({
								...field,
								value: textValue(creative, field.key),
							}))
							.filter((field) => field.value);
						if (rows.length === 0) return null;
						return (
							<section
								key={group.id}
								className="content-preview-section"
								data-testid={`creative-preview-${group.id}`}
							>
								<h3>{group.title}</h3>
								<dl className="content-preview-grid">
									{rows.map((field) => (
										<div
											key={String(field.key)}
											className={`content-preview-field${
												field.wide ? " wide" : ""
											}`}
										>
											<dt>{field.label}</dt>
											<dd>{field.value}</dd>
										</div>
									))}
								</dl>
							</section>
						);
					})}

					{scenes.length > 0 ? (
						<section
							className="content-preview-section"
							data-testid="creative-preview-scenes"
						>
							<h3>场景清单</h3>
							<ul className="content-preview-list">
								{scenes.map((scene) => (
									<li key={scene}>{scene}</li>
								))}
							</ul>
						</section>
					) : null}

					{keywords.length > 0 ? (
						<section className="content-preview-section">
							<h3>关键词</h3>
							<div className="content-preview-keywords">
								{keywords.map((keyword) => (
									<span key={keyword}>{keyword}</span>
								))}
							</div>
						</section>
					) : null}
				</>
			)}
		</section>
	);
}
