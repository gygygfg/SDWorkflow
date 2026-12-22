# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/desk-polish.spec.ts >> files desk recent asset opens the editor with that asset selected
- Location: ui/tests/desk-polish.spec.ts:211:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  114 | 	// 在「全部」里通过，素材不会从当前列表消失，方便确认状态立即回写。
  115 | 	await page.getByTestId("review-filter-all").click();
  116 | 	await page
  117 | 		.locator(".review-card")
  118 | 		.first()
  119 | 		.getByRole("button", { name: "详情" })
  120 | 		.click();
  121 | 	const detail = page.locator(".review-detail");
  122 | 	await expect(detail).toBeVisible();
  123 | 	await expect(detail).toContainText("image");
  124 | 
  125 | 	// 详情里通过 → 状态立即更新。
  126 | 	await detail.getByRole("button", { name: "通过", exact: true }).click();
  127 | 	await expect(detail.locator(".state")).toHaveText("approved");
  128 | 
  129 | 	// Esc 关闭。
  130 | 	await page.keyboard.press("Escape");
  131 | 	await expect(page.locator(".review-detail")).toHaveCount(0);
  132 | 
  133 | 	// 打回需要原因；已打回的素材才出现「彻底删除」，且要二次确认。
  134 | 	await page.getByTestId("review-filter-pending").click();
  135 | 	await expect(page.locator(".review-card")).toHaveCount(1);
  136 | 	const peak = page.locator(".review-card").first();
  137 | 	const filename = (await peak.locator(".asset-path").textContent()) ?? "";
  138 | 	await peak.getByRole("button", { name: "详情" }).click();
  139 | 	page.once("dialog", (dialog) => dialog.accept("构图不对"));
  140 | 	await page
  141 | 		.locator(".review-detail")
  142 | 		.getByRole("button", { name: "打回", exact: true })
  143 | 		.click();
  144 | 	await expect(page.locator(".review-detail")).toHaveCount(0);
  145 | 
  146 | 	await page.getByTestId("review-filter-rejected").click();
  147 | 	await expect(page.locator(".review-card")).toHaveCount(1);
  148 | 	await page
  149 | 		.locator(".review-card")
  150 | 		.first()
  151 | 		.getByRole("button", { name: "详情" })
  152 | 		.click();
  153 | 	await expect(page.locator(".review-detail")).toContainText(filename);
  154 | 
  155 | 	const purge = page.locator(".review-purge button");
  156 | 	await purge.click();
  157 | 	await expect(purge).toHaveText("确认彻底删除");
  158 | 	await purge.click();
  159 | 	await expect(page.locator(".review-detail")).toHaveCount(0);
  160 | 	await expect(page.locator(".review-card")).toHaveCount(0);
  161 | });
  162 | 
  163 | test("job desk lists workflow runs with input and state", async ({
  164 | 	page,
  165 | 	request,
  166 | }) => {
  167 | 	await page.goto("/ui/");
  168 | 	const project = `RUNS-${Date.now()}`;
  169 | 	await newProject(page, project);
  170 | 
  171 | 	const projects = (
  172 | 		await (await request.get("/api/v1/projects?limit=100")).json()
  173 | 	).data as Array<{
  174 | 		id: string;
  175 | 		name: string;
  176 | 	}>;
  177 | 	const projectId = must(projects.find((item) => item.name === project)).id;
  178 | 	const created = await request.post(
  179 | 		`/api/v1/projects/${projectId}/workflows`,
  180 | 		{
  181 | 			data: {
  182 | 				name: "任务页流程",
  183 | 				doc: {
  184 | 					nodes: [{ id: "n1", kind: "text", prompt: "写 {{input.topic}}" }],
  185 | 				},
  186 | 			},
  187 | 		},
  188 | 	);
  189 | 	expect(created.ok()).toBeTruthy();
  190 | 	const workflow = (await created.json()).data as { id: string };
  191 | 	const run = await request.post(`/api/v1/workflows/${workflow.id}/runs`, {
  192 | 		data: { input: { topic: "猫" } },
  193 | 	});
  194 | 	expect(run.ok()).toBeTruthy();
  195 | 
  196 | 	await page.getByTestId("tab-jobs").click();
  197 | 	await page.getByTestId("jobs-tab-runs").click();
  198 | 	await expect(page.getByLabel("工作流")).toHaveValue(workflow.id);
  199 | 	await expect(page.locator(".job-run-list .job-row")).toHaveCount(1);
  200 | 	await expect(page.locator(".job-run-list .job-row")).toContainText(
  201 | 		/queued|running|succeeded|failed/,
  202 | 	);
  203 | 
  204 | 	await page.locator(".job-run-list .job-row").first().click();
  205 | 	await expect(page.locator(".jobs-desk .desk-head h2")).toHaveText(
  206 | 		"任务页流程",
  207 | 	);
  208 | 	await expect(page.locator(".jobs-desk")).toContainText('"topic": "猫"');
  209 | });
  210 | 
  211 | test("files desk recent asset opens the editor with that asset selected", async ({
  212 | 	page,
  213 | }) => {
> 214 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  215 | 	await newProject(page, `RECENT-${Date.now()}`);
  216 | 	await page.getByLabel("导入素材").setInputFiles({
  217 | 		name: "picked.png",
  218 | 		mimeType: "image/png",
  219 | 		buffer: PNG,
  220 | 	});
  221 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  222 | 
  223 | 	await page.getByTestId("tab-files").click();
  224 | 	await expect(page.locator(".recent-asset")).toHaveCount(1);
  225 | 	await page.locator(".recent-asset").click();
  226 | 
  227 | 	await expect(page.locator(".asset-sidebar")).toBeVisible();
  228 | 	await expect(page.locator(".asset-list .asset.on")).toHaveCount(1);
  229 | 	await expect(page.getByRole("button", { name: "P 图" })).toBeVisible();
  230 | 	await expect(page.locator(".pe")).toHaveCount(0);
  231 | });
  232 | 
  233 | test("desktop settings persist tray / exit close behavior", async ({
  234 | 	page,
  235 | 	request,
  236 | }) => {
  237 | 	await page.goto("/ui/");
  238 | 	await page.getByTestId("tab-config").click();
  239 | 	await page.getByTestId("config-cat-desktop").click();
  240 | 
  241 | 	await expect(page.getByTestId("close-behavior-tray")).toBeChecked();
  242 | 	await page.getByTestId("close-behavior-exit").click();
  243 | 	await expect(page.getByTestId("close-behavior-exit")).toBeChecked();
  244 | 
  245 | 	const resolved = async () =>
  246 | 		(await (await request.get("/api/v1/config/desktop/default/resolve")).json())
  247 | 			.data.value.close_behavior as string;
  248 | 	await expect.poll(resolved).toBe("exit");
  249 | 
  250 | 	// 改回默认，避免影响同一轮 E2E 的其它用例。
  251 | 	await page.getByTestId("close-behavior-tray").click();
  252 | 	await expect.poll(resolved).toBe("tray");
  253 | });
  254 | 
  255 | test("model settings page removes auto-configured role cards", async ({
  256 | 	page,
  257 | }) => {
  258 | 	await page.goto("/ui/");
  259 | 	await page.getByTestId("tab-config").click();
  260 | 	await page.getByTestId("config-cat-models").click();
  261 | 	await expect(
  262 | 		page.getByRole("heading", { name: "模型", exact: true }),
  263 | 	).toBeVisible();
  264 | 	await expect(page.locator(".model-card")).toHaveCount(0);
  265 | 	await expect(page.getByText("剧本、提示词、分镜描述")).toHaveCount(0);
  266 | 	await expect(page.getByText("镜头视频（默认走 ComfyUI）")).toHaveCount(0);
  267 | 	await expect(page.getByTestId("provider-card-bailian")).toHaveCount(0);
  268 | 
  269 | 	await page.getByTestId("config-cat-providers").click();
  270 | 	await expect(
  271 | 		page.getByRole("heading", { name: "供应商", exact: true }),
  272 | 	).toBeVisible();
  273 | 	await expect(page.getByTestId("provider-card-bailian")).toBeVisible();
  274 | });
  275 | 
  276 | test("import and clear a ComfyUI workflow without editing JSON", async ({
  277 | 	page,
  278 | 	request,
  279 | }) => {
  280 | 	await page.goto("/ui/");
  281 | 	await page.getByTestId("tab-config").click();
  282 | 	await page.getByTestId("config-cat-models").click();
  283 | 
  284 | 	const panel = page.locator(".comfy-workflow-panel");
  285 | 	await expect(panel).toContainText("未配置");
  286 | 	await panel.getByLabel("导入 ComfyUI 工作流").setInputFiles({
  287 | 		name: "comfy.json",
  288 | 		mimeType: "application/json",
  289 | 		buffer: Buffer.from(JSON.stringify({ 1: { class_type: "KSampler" } })),
  290 | 	});
  291 | 	await expect(panel).toContainText("已配置");
  292 | 
  293 | 	await expect
  294 | 		.poll(async () => {
  295 | 			const status = (
  296 | 				await (await request.get("/api/v1/providers/status")).json()
  297 | 			).data.providers as Array<{ role: string; workflow_ready?: boolean }>;
  298 | 			return status.find((item) => item.role === "video")?.workflow_ready;
  299 | 		})
  300 | 		.toBe(true);
  301 | 
  302 | 	await panel.getByRole("button", { name: "清除" }).click();
  303 | 	await expect(panel).toContainText("未配置");
  304 | 	await request.delete("/api/v1/config/models/video?scope=global");
  305 | });
  306 | 
  307 | test("global resources are inherited by projects and built-ins save as editable copies", async ({
  308 | 	page,
  309 | }) => {
  310 | 	await page.goto("/ui/");
  311 | 	await newProject(page, `LIB-${Date.now()}`);
  312 | 	await page.getByTestId("tab-config").click();
  313 | 
  314 | 	// 工作流：工程自动继承全局；内置项可编辑并另存到项目，不再有复制按钮。
```