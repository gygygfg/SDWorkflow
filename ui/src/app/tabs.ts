export type View =
	| "files"
	| "editor"
	| "review"
	| "jobs"
	| "blockout"
	| "sources"
	| "platforms"
	| "exports"
	| "config";

/** 顶栏工作台：左侧栏由各个 Desk 自己渲染，切换标签就换一整套左栏 + 主区。 */
export const TABS: { id: View; label: string; title: string }[] = [
	{
		id: "files",
		label: "文件",
		title: "文件：工程、工程包与导出记录（Alt+1）",
	},
	{ id: "editor", label: "剪辑", title: "剪辑：素材、预览与时间轴（Alt+2）" },
	{ id: "review", label: "审阅", title: "审阅：待审、返工与批量处理（Alt+3）" },
	{ id: "jobs", label: "任务", title: "任务：作业队列与运行记录（Alt+4）" },
	{ id: "blockout", label: "3D", title: "3D 白模（Alt+5）" },
	{ id: "sources", label: "素材源", title: "素材源与评测（Alt+6）" },
	{ id: "platforms", label: "平台", title: "平台登录与发布（Alt+7）" },
	{ id: "exports", label: "导出", title: "批次导出（Alt+8）" },
	{
		id: "config",
		label: "配置",
		title: "配置：提示词、工作流、模型与系统（Alt+9）",
	},
];

export const TAB_ORDER: View[] = TABS.map((tab) => tab.id);
