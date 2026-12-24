export type ConfigCategory =
	| "creative"
	| "workflows"
	| "characters"
	| "styles"
	| "effects"
	| "models"
	| "providers"
	| "cost"
	| "devices"
	| "desktop"
	| "review"
	| "agent"
	| "layout"
	| "update"
	| "diagnostics";

export type ConfigCategoryMeta = {
	id: ConfigCategory;
	label: string;
	hint: string;
	group: string;
};

export const CONFIG_CATEGORIES: ConfigCategoryMeta[] = [
	{
		id: "creative",
		label: "项目设定",
		hint: "画风 / 人物 / 场景 / 提示词约束",
		group: "制作",
	},
	{ id: "workflows", label: "工作流", hint: "DAG、运行记录", group: "制作" },
	{ id: "characters", label: "角色卡", hint: "人物一致性", group: "制作" },
	{ id: "styles", label: "风格卡", hint: "全局 / 工程风格库", group: "制作" },
	{
		id: "effects",
		label: "特效模板",
		hint: "转场 / 强调 / 文字",
		group: "制作",
	},
	{ id: "models", label: "模型", hint: "本机模型 / ComfyUI", group: "模型" },
	{
		id: "providers",
		label: "供应商",
		hint: "云端模型 / 密钥状态",
		group: "模型",
	},
	{ id: "cost", label: "用量与账单", hint: "花费 / 对账", group: "系统" },
	{ id: "devices", label: "设备配对", hint: "手机 / 公网", group: "系统" },
	{ id: "desktop", label: "桌面", hint: "关窗行为 / 后台服务", group: "系统" },
	{
		id: "review",
		label: "审阅",
		hint: "手动导入 / 自动通过",
		group: "系统",
	},
	{ id: "agent", label: "Agent", hint: "发送方式 / 工具确认", group: "系统" },
	{
		id: "layout",
		label: "布局",
		hint: "组件大小 / 位置 / 显示",
		group: "系统",
	},
	{ id: "update", label: "更新", hint: "检查 / 安装", group: "系统" },
	{ id: "diagnostics", label: "诊断", hint: "计数 / 健康检查", group: "系统" },
];
