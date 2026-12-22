# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/desk-polish.spec.ts >> job desk lists workflow runs with input and state
- Location: ui/tests/desk-polish.spec.ts:163:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  67  | 
  68  | 	await page.getByTestId("sidebar-toggle").click();
  69  | 	await expect(page.getByTestId("drawer-backdrop")).toBeVisible();
  70  | 	await expect(sidebar).toBeInViewport();
  71  | 
  72  | 	await page
  73  | 		.getByTestId("drawer-backdrop")
  74  | 		.click({ position: { x: 620, y: 400 } });
  75  | 	await expect(page.getByTestId("drawer-backdrop")).toHaveCount(0);
  76  | 
  77  | 	await page.getByTestId("agent-toggle").click();
  78  | 	await expect(page.locator(".agent-dock")).toBeInViewport();
  79  | 	await page.keyboard.press("Escape");
  80  | 	await expect(page.getByTestId("drawer-backdrop")).toHaveCount(0);
  81  | });
  82  | 
  83  | test("review card opens a detail drawer with history and safe purge", async ({
  84  | 	page,
  85  | }) => {
  86  | 	await page.goto("/ui/");
  87  | 	await newProject(page, `REVDETAIL-${Date.now()}`);
  88  | 	await page.getByLabel("导入素材").setInputFiles([
  89  | 		{ name: "keep.png", mimeType: "image/png", buffer: PNG },
  90  | 		{
  91  | 			name: "drop.txt",
  92  | 			mimeType: "text/plain",
  93  | 			buffer: Buffer.from("第二段字幕"),
  94  | 		},
  95  | 	]);
  96  | 	await expect(page.locator(".asset-list li")).toHaveCount(2);
  97  | 
  98  | 	await page.getByTestId("tab-review").click();
  99  | 	await expect(page.locator(".review-card")).toHaveCount(2);
  100 | 	const card = page.locator(".review-card").first();
  101 | 	expect(await card.evaluate((node) => getComputedStyle(node).display)).toBe(
  102 | 		"grid",
  103 | 	);
  104 | 	const shotBox = await card.locator(".review-shot").boundingBox();
  105 | 	const infoBox = await card.locator(".review-card-info").boundingBox();
  106 | 	const cardBox = await card.boundingBox();
  107 | 	expect(cardBox).not.toBeNull();
  108 | 	expect(shotBox).not.toBeNull();
  109 | 	expect(infoBox).not.toBeNull();
  110 | 	expect(must(cardBox).height).toBeLessThan(220);
  111 | 	expect(must(infoBox).x).toBeGreaterThan(must(shotBox).x + 80);
  112 | 	await expect(card.locator(".label-form")).toHaveCount(0);
  113 | 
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
> 167 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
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
```