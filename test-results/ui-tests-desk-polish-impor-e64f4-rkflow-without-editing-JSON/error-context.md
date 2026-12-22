# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/desk-polish.spec.ts >> import and clear a ComfyUI workflow without editing JSON
- Location: ui/tests/desk-polish.spec.ts:276:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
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
  214 | 	await page.goto("/ui/");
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
> 280 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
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
  315 | 	await page.getByTestId("config-cat-workflows").click();
  316 | 	await page.getByRole("button", { name: "全局", exact: true }).click();
  317 | 	await expect(
  318 | 		page.getByRole("button", { name: "短剧三镜头起步" }),
  319 | 	).toBeVisible();
  320 | 	await page.getByRole("button", { name: "短剧三镜头起步" }).click();
  321 | 	await expect(page.locator(".workflow-node-details").first()).toContainText(
  322 | 		"options",
  323 | 	);
  324 | 	await expect(page.locator(".workflow-node-details").first()).toContainText(
  325 | 		"matrix",
  326 | 	);
  327 | 	await expect(page.getByRole("button", { name: "复制到工程" })).toHaveCount(0);
  328 | 	await expect(
  329 | 		page.getByRole("button", { name: "保存到全局", exact: true }),
  330 | 	).toBeVisible();
  331 | 	const workflowCopy = `工程工作流-${Date.now()}`;
  332 | 	await page.getByLabel("工作流名称").fill(workflowCopy);
  333 | 	await page.getByRole("button", { name: "保存到项目", exact: true }).click();
  334 | 	await expect(page.getByText("已保存到工程工作流")).toBeVisible();
  335 | 	await page.getByRole("button", { name: "关闭工作流编辑" }).click();
  336 | 	await expect(page.getByRole("button", { name: workflowCopy })).toBeVisible();
  337 | 	await page.getByRole("button", { name: "全局", exact: true }).click();
  338 | 	await expect(
  339 | 		page.getByRole("button", { name: "短剧三镜头起步" }),
  340 | 	).toBeVisible();
  341 | 	await expect(page.getByRole("button", { name: workflowCopy })).toHaveCount(0);
  342 | 
  343 | 	// 风格卡：工程自动包含全局；编辑内置卡并保存到项目会生成自定义副本。
  344 | 	await page.getByTestId("config-cat-styles").click();
  345 | 	await page.getByRole("button", { name: "全局", exact: true }).click();
  346 | 	await expect(page.locator(".style-library-card")).toHaveCount(20);
  347 | 	await expect(page.locator(".style-library-card svg")).toHaveCount(0);
  348 | 	await page.getByRole("button", { name: "扁平矢量", exact: true }).click();
  349 | 	const styleDialog = page.getByRole("dialog", { name: "编辑风格卡" });
  350 | 	await expect(styleDialog).toBeVisible();
  351 | 	await expect(page.locator(".styles-panel > section.panel")).toHaveCount(1);
  352 | 	await expect(page.getByText("内置 · 保存为副本")).toBeVisible();
  353 | 	await expect(page.getByRole("button", { name: "复制到工程" })).toHaveCount(0);
  354 | 	const styleCopy = `工程风格-${Date.now()}`;
  355 | 	await page.getByLabel("名称", { exact: true }).fill(styleCopy);
  356 | 	await page.getByRole("button", { name: "保存到项目", exact: true }).click();
  357 | 	await expect(page.getByText("已保存到工程风格卡")).toBeVisible();
  358 | 	await expect(styleDialog).toHaveCount(0);
  359 | 	await expect(
  360 | 		page.getByRole("button", { name: styleCopy, exact: true }),
  361 | 	).toBeVisible();
  362 | 	await expect(
  363 | 		page.getByRole("button", { name: "扁平矢量", exact: true }),
  364 | 	).toBeVisible();
  365 | 	await page.getByRole("button", { name: "全局", exact: true }).click();
  366 | 	await expect(
  367 | 		page.getByRole("button", { name: styleCopy, exact: true }),
  368 | 	).toHaveCount(0);
  369 | 
  370 | 	// 特效模板：同样继承全局并支持另存到项目。
  371 | 	await page.getByTestId("config-cat-effects").click();
  372 | 	await page.getByRole("button", { name: "全局", exact: true }).click();
  373 | 	await page.getByRole("button", { name: "干净淡入淡出", exact: true }).click();
  374 | 	await expect(page.getByRole("button", { name: "复制到工程" })).toHaveCount(0);
  375 | 	const effectCopy = `工程特效-${Date.now()}`;
  376 | 	await page.getByLabel("名称", { exact: true }).fill(effectCopy);
  377 | 	await page.getByRole("button", { name: "保存到项目", exact: true }).click();
  378 | 	await expect(page.getByText("已保存到工程特效模板")).toBeVisible();
  379 | 	await expect(
  380 | 		page.getByRole("button", { name: effectCopy, exact: true }),
```