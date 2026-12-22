import { useState } from "react";

import { ComponentScope } from "../../app/ComponentScope";
import {
	CONFIG_CATEGORIES,
	type ConfigCategory,
} from "../../app/configCategories";
import { CharacterPanel } from "../characters/CharacterPanel";
import { BillingPanel } from "../cost/BillingPanel";
import { UsagePanel } from "../cost/UsagePanel";
import { DiagnosticsPanel } from "../diagnostics/DiagnosticsPanel";
import { EffectTemplatesPanel } from "../effects/EffectTemplatesPanel";
import { ProjectCreativePanel } from "../projects/ProjectCreativePanel";
import { PromptPanel } from "../prompts/PromptPanel";
import { StyleCardsPanel } from "../styles/StyleCardsPanel";
import { UpdatePanel } from "../update/UpdatePanel";
import { WorkflowsPanel } from "../workflows/WorkflowsPanel";
import { AgentSettingsPanel } from "./AgentSettingsPanel";
import { DesktopSettingsPanel } from "./DesktopSettingsPanel";
import { LayoutSettingsPanel } from "./LayoutSettingsPanel";
import { MobilePairingPanel } from "./MobilePairingPanel";
import {
	ModelSettingsPanel,
	ProviderSettingsPanel,
} from "./ModelSettingsPanel";

type Props = {
	projectId: string | null;
	category?: ConfigCategory;
	onCategoryChange?: (category: ConfigCategory) => void;
};

/** 配置：左分类，右编辑器；模型、系统、制作分开，常用项不暴露原始 JSON。 */
export function ConfigDesk({ projectId, category, onCategoryChange }: Props) {
	const [internalCat, setInternalCat] = useState<ConfigCategory>("models");
	const cat = category ?? internalCat;
	const setCat = (next: ConfigCategory) => {
		setInternalCat(next);
		onCategoryChange?.(next);
	};
	const groups = Array.from(
		new Set(CONFIG_CATEGORIES.map((item) => item.group)),
	);
	const needsProject = cat === "prompts" || cat === "creative";
	const categoryMeta = CONFIG_CATEGORIES.find((item) => item.id === cat);

	const content =
		needsProject && !projectId ? (
			<div className="main empty">
				<div>
					<h1>先选一个工程</h1>
					<p className="muted">
						提示词编译和项目设定需要绑定工程；工作流、角色卡、风格卡和特效模板可先浏览全局资源。
					</p>
				</div>
			</div>
		) : cat === "creative" ? (
			<ProjectCreativePanel projectId={projectId as string} />
		) : cat === "prompts" ? (
			<PromptPanel projectId={projectId} />
		) : cat === "workflows" ? (
			<WorkflowsPanel projectId={projectId} />
		) : cat === "characters" ? (
			<CharacterPanel projectId={projectId} />
		) : cat === "styles" ? (
			<StyleCardsPanel projectId={projectId} />
		) : cat === "effects" ? (
			<EffectTemplatesPanel projectId={projectId} />
		) : cat === "models" ? (
			<ModelSettingsPanel />
		) : cat === "providers" ? (
			<ProviderSettingsPanel />
		) : cat === "cost" ? (
			<main className="main cost-settings">
				<UsagePanel />
				<BillingPanel />
			</main>
		) : cat === "devices" ? (
			<main className="main device-settings">
				<MobilePairingPanel />
			</main>
		) : cat === "desktop" ? (
			<DesktopSettingsPanel />
		) : cat === "agent" ? (
			<AgentSettingsPanel />
		) : cat === "layout" ? (
			<LayoutSettingsPanel />
		) : cat === "update" ? (
			<main className="main update-settings">
				<UpdatePanel />
			</main>
		) : (
			<main className="main diagnostics-settings">
				<DiagnosticsPanel />
			</main>
		);

	return (
		<>
			<aside className="sidebar config-sidebar">
				<div className="section-title">配置</div>
				{groups.map((group) => (
					<div className="config-group" key={group}>
						<div className="config-group-label">{group}</div>
						{CONFIG_CATEGORIES.filter((item) => item.group === group).map(
							(item) => (
								<button
									type="button"
									key={item.id}
									className={cat === item.id ? "config-cat on" : "config-cat"}
									data-testid={`config-cat-${item.id}`}
									data-guide-id={`config-cat-${item.id}`}
									onClick={() => setCat(item.id)}
									title={item.hint}
								>
									{item.label}
								</button>
							),
						)}
					</div>
				))}
				<p className="muted config-side-note">
					常用配置已按「制作 / 模型 /
					系统」分开；每个组件右上角可自定义界面并跳回对应配置。
				</p>
			</aside>

			<main className="content config-desk">
				<ComponentScope
					componentId={`config-${cat}`}
					label={`配置 · ${categoryMeta?.label ?? cat}`}
					configCategory={cat}
					as="div"
					className="config-component-scope"
				>
					{content}
				</ComponentScope>
			</main>
		</>
	);
}
