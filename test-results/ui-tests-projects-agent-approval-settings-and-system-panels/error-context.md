# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/projects.spec.ts >> agent approval settings and system panels
- Location: ui/tests/projects.spec.ts:1033:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  934  | 		"position",
  935  | 	);
  936  | 	await node1.getByLabel("节点 1 标签").fill("关键帧");
  937  | 	await node1.getByLabel("节点 1 执行条件").fill("{{input.topic}} contains 猫");
  938  | 	await node1.getByLabel("节点 1 options").fill('{"width":1024,"height":576}');
  939  | 	await node1.getByLabel("节点 1 matrix").fill('{"style":["水彩","油画"]}');
  940  | 	await node1.getByRole("button", { name: "应用节点参数" }).click();
  941  | 	await expect(node1.locator(".workflow-node-details")).toContainText("关键帧");
  942  | 	await expect(node1.locator(".workflow-node-details")).toContainText("水彩");
  943  | 
  944  | 	const node2 = page.locator(".workflow-node").nth(1);
  945  | 	await node2.getByLabel("节点 2 讨论参与者").fill("编剧, 导演");
  946  | 	await node2.getByLabel("节点 2 讨论轮数").fill("3");
  947  | 	await node2.getByRole("button", { name: "应用节点参数" }).click();
  948  | 
  949  | 	const node3 = page.locator(".workflow-node").nth(2);
  950  | 	await node3.getByLabel("节点 3 循环变量").fill("style");
  951  | 	await node3.getByLabel("节点 3 循环取值").fill("水彩, 油画");
  952  | 	await node3.getByRole("button", { name: "应用节点参数" }).click();
  953  | 
  954  | 	await page.getByRole("button", { name: "保存到项目", exact: true }).click();
  955  | 	await expect(page.getByText("revision 2", { exact: true })).toBeVisible();
  956  | 
  957  | 	const projects = (
  958  | 		await (await request.get("/api/v1/projects?limit=100")).json()
  959  | 	).data as Array<{ id: string; name: string }>;
  960  | 	const projectId = must(projects.find((item) => item.name === project)).id;
  961  | 	const workflows = (
  962  | 		await (await request.get(`/api/v1/projects/${projectId}/workflows`)).json()
  963  | 	).data as Array<{
  964  | 		id: string;
  965  | 		name: string;
  966  | 		doc: {
  967  | 			nodes: Array<Record<string, unknown>>;
  968  | 		};
  969  | 	}>;
  970  | 	const saved = must(workflows.find((item) => item.name === "参数明细流程"));
  971  | 	expect(saved.doc.nodes[0]?.label).toBe("关键帧");
  972  | 	expect(saved.doc.nodes[0]?.when).toBe("{{input.topic}} contains 猫");
  973  | 	expect(saved.doc.nodes[0]?.options).toEqual({ width: 1024, height: 576 });
  974  | 	expect(saved.doc.nodes[0]?.matrix).toEqual({ style: ["水彩", "油画"] });
  975  | 	expect(saved.doc.nodes[1]?.discussion).toEqual({
  976  | 		participants: ["编剧", "导演"],
  977  | 		rounds: 3,
  978  | 		synthesis: true,
  979  | 	});
  980  | 	expect(saved.doc.nodes[2]?.loop).toEqual({
  981  | 		var: "style",
  982  | 		items: ["水彩", "油画"],
  983  | 	});
  984  | });
  985  | 
  986  | test("export a workflow and import it back as a bundle", async ({
  987  | 	page,
  988  | 	request,
  989  | }) => {
  990  | 	await page.goto("/ui/");
  991  | 	const project = `WFIO-${Date.now()}`;
  992  | 	await createProject(page, project);
  993  | 
  994  | 	await page.getByTestId("tab-config").click();
  995  | 	await page.getByTestId("config-cat-workflows").click();
  996  | 	await page.getByRole("button", { name: "工程", exact: true }).click();
  997  | 	await page.getByLabel("工作流名称").fill("导出源流程");
  998  | 	await page.getByRole("button", { name: "新建工程工作流" }).click();
  999  | 	await expect(page.getByText("1 个节点")).toBeVisible();
  1000 | 
  1001 | 	const projects = (
  1002 | 		await (await request.get("/api/v1/projects?limit=100")).json()
  1003 | 	).data as Array<{ id: string; name: string }>;
  1004 | 	const projectId = must(projects.find((item) => item.name === project)).id;
  1005 | 	const workflows = (
  1006 | 		await (await request.get(`/api/v1/projects/${projectId}/workflows`)).json()
  1007 | 	).data as Array<{ id: string; name: string }>;
  1008 | 	const source = must(workflows.find((item) => item.name === "导出源流程"));
  1009 | 	const exported = await request.get(`/api/v1/workflows/${source.id}/export`);
  1010 | 	expect(exported.headers()["content-disposition"]).toContain(".sdwflow.json");
  1011 | 	const bundle = JSON.parse(await exported.text());
  1012 | 	bundle.name = "导入的流程";
  1013 | 
  1014 | 	const file = {
  1015 | 		name: "workflow.sdwflow.json",
  1016 | 		mimeType: "application/json",
  1017 | 		buffer: Buffer.from(JSON.stringify(bundle)),
  1018 | 	};
  1019 | 	await page.getByLabel("导入工作流").setInputFiles(file);
  1020 | 	await expect(page.getByText("导入 1 个，跳过 0 个")).toBeVisible();
  1021 | 	const imported = page.locator(".diagnostics-list li").filter({
  1022 | 		has: page.getByRole("button", { name: "导入的流程" }),
  1023 | 	});
  1024 | 	await expect(imported).toContainText("1 个节点");
  1025 | 	await expect(page.getByRole("link", { name: "导出" })).toBeVisible();
  1026 | 
  1027 | 	// 再导一次同一个包 → 同名跳过。
  1028 | 	await page.getByLabel("导入工作流").setInputFiles(file);
  1029 | 	await expect(page.getByText(/导入 0 个，跳过 1 个/)).toBeVisible();
  1030 | 	await expect(page.getByText(/已存在同名工作流/)).toBeVisible();
  1031 | });
  1032 | 
  1033 | test("agent approval settings and system panels", async ({ page, request }) => {
> 1034 | 	await page.goto("/ui/");
       |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  1035 | 	await page.getByTestId("tab-config").click();
  1036 | 	await page.getByTestId("config-cat-agent").click();
  1037 | 	await expect(page.getByRole("heading", { name: "Agent 审批" })).toBeVisible();
  1038 | 	await expect(page.getByTestId("agent-approval-none")).toBeChecked();
  1039 | 
  1040 | 	const approval = async () =>
  1041 | 		(await (await request.get("/api/v1/config/agent/approval/resolve")).json())
  1042 | 			.data.value as {
  1043 | 			all: boolean;
  1044 | 			tools: string[];
  1045 | 		};
  1046 | 
  1047 | 	await page.getByTestId("agent-approval-all").click();
  1048 | 	await page.getByRole("button", { name: "保存审批设置" }).click();
  1049 | 	await expect.poll(async () => (await approval()).all).toBe(true);
  1050 | 
  1051 | 	await page.getByTestId("agent-approval-tools").click();
  1052 | 	await expect(page.locator(".approval-tools li").first()).toBeVisible();
  1053 | 	const toolName = (
  1054 | 		(await page.locator(".approval-tools li b").first().textContent()) ?? ""
  1055 | 	).trim();
  1056 | 	await page.getByLabel(`审批工具 ${toolName}`).check();
  1057 | 	await page.getByRole("button", { name: "保存审批设置" }).click();
  1058 | 	await expect.poll(async () => (await approval()).tools).toContain(toolName);
  1059 | 
  1060 | 	// 恢复默认不拦截，避免影响其它用例。
  1061 | 	await page.getByTestId("agent-approval-none").click();
  1062 | 	await page.getByRole("button", { name: "保存审批设置" }).click();
  1063 | 	await expect.poll(async () => (await approval()).all).toBe(false);
  1064 | 
  1065 | 	// 系统分类拆分后，更新/账单/诊断各自独立。
  1066 | 	await page.getByTestId("config-cat-update").click();
  1067 | 	// 显式把 SDW_UPDATE_URL 设为空（E2E 服务启动时）时，更新面板要明确提示关闭。
  1068 | 	await expect(
  1069 | 		page.getByText(
  1070 | 			"更新源已关闭（SDW_UPDATE_URL 为空）；未设置时默认用内置更新源。",
  1071 | 		),
  1072 | 	).toBeVisible();
  1073 | 	await expect(page.getByRole("button", { name: "检查更新" })).toBeVisible();
  1074 | 
  1075 | 	await page.getByTestId("config-cat-cost").click();
  1076 | 	// 费用对账：没有付费调用时明确提示，不显示假数据。
  1077 | 	await expect(page.getByText("费用用量与对账")).toBeVisible();
  1078 | 	await expect(page.getByText("这段时间还没有付费调用。")).toBeVisible();
  1079 | 
  1080 | 	// 账单对账：导入一张账单，能看到与程序用量的差额，再删除。
  1081 | 	await expect(page.getByText("供应商账单对账")).toBeVisible();
  1082 | 	await expect(
  1083 | 		page.getByText("还没有账单；导入后这里会显示与程序用量的差额。"),
  1084 | 	).toBeVisible();
  1085 | 	await page.getByLabel("供应商").fill("deepseek");
  1086 | 	await page.getByLabel("模型（可空）").fill("deepseek-chat");
  1087 | 	await page.getByLabel("金额").fill("12.5");
  1088 | 	await page.getByLabel("周期开始").fill("2026-12-01");
  1089 | 	await page.getByLabel("周期结束").fill("2026-12-07");
  1090 | 	await page.getByRole("button", { name: "导入账单" }).click();
  1091 | 	await expect(page.getByText("已导入账单")).toBeVisible();
  1092 | 	await expect(
  1093 | 		page.locator(".billing-panel").getByText("deepseek", { exact: true }),
  1094 | 	).toBeVisible();
  1095 | 	await expect(page.getByText(/差额 12\.50/).first()).toBeVisible();
  1096 | 	await page.getByRole("button", { name: "删除账单" }).click();
  1097 | 	await expect(page.getByText("已删除账单")).toBeVisible();
  1098 | 	await expect(
  1099 | 		page.getByText("还没有账单；导入后这里会显示与程序用量的差额。"),
  1100 | 	).toBeVisible();
  1101 | 
  1102 | 	await page.getByTestId("config-cat-diagnostics").click();
  1103 | 	// 诊断面板：数据目录、检查项、复制按钮、日志上传入口。
  1104 | 	await expect(
  1105 | 		page.getByRole("button", { name: "复制诊断信息" }),
  1106 | 	).toBeVisible();
  1107 | 	await expect(page.getByText("database", { exact: true })).toBeVisible();
  1108 | 	await expect(page.getByText("data_dir", { exact: true })).toBeVisible();
  1109 | 	await expect(page.getByText("log_upload", { exact: true })).toBeVisible();
  1110 | 	// E2E 服务没有日志上传配置：诊断页可以直接填写地址/Token，并明确显示未配置。
  1111 | 	const logSettings = page.locator(".log-upload-settings");
  1112 | 	await expect(logSettings).toContainText("未配置");
  1113 | 	await expect(logSettings.getByLabel("日志上传地址")).toBeEditable();
  1114 | 	await expect(logSettings.getByLabel("日志上传 Token")).toBeEditable();
  1115 | 	const logUpload = page.locator(".log-upload");
  1116 | 	await expect(logUpload).toContainText("未配置");
  1117 | 	await expect(logUpload).toContainText("上传地址与 Token");
  1118 | });
  1119 | 
  1120 | test("show provider status without leaking keys", async ({ page }) => {
  1121 | 	await page.goto("/ui/");
  1122 | 	await page.getByTestId("tab-config").click();
  1123 | 	await page.getByTestId("config-cat-providers").click();
  1124 | 	await page.getByText("模型供应商（只读）").click();
  1125 | 	const row = page
  1126 | 		.locator(".diagnostics-list li")
  1127 | 		.filter({ hasText: "SDW_TEXT_KEY" });
  1128 | 	await expect(row).toContainText("openai_compatible");
  1129 | 	await expect(row).toContainText("本地");
  1130 | 	await expect(row).toContainText("未设置");
  1131 | 	await expect(page.getByText(/本地 6 · 云端 0/)).toBeVisible();
  1132 | 
  1133 | 	await page.getByTestId("config-cat-models").click();
  1134 | 	// 本地模型按功能分组，每个模型都有真实下载按钮。
```