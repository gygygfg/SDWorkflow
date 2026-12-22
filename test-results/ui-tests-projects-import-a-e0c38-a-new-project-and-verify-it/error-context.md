# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/projects.spec.ts >> import a .sdwpack as a new project and verify it
- Location: ui/tests/projects.spec.ts:126:1

# Error details

```
TypeError: apiRequestContext.post: Invalid URL
```

# Test source

```ts
  35  | 	await createProject(page, name);
  36  | 
  37  | 	await page.getByTestId("tab-jobs").click();
  38  | 	await page.getByPlaceholder("提示词 / 说明").fill("会被取消的作业");
  39  | 	await page.getByRole("button", { name: "创建作业" }).click();
  40  | 	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
  41  | 		"queued",
  42  | 	);
  43  | 
  44  | 	await page.getByRole("button", { name: "取消", exact: true }).click();
  45  | 	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
  46  | 		"cancelled",
  47  | 	);
  48  | 
  49  | 	// 终态作业不能再取消。
  50  | 	await expect(
  51  | 		page.getByRole("button", { name: "取消", exact: true }),
  52  | 	).toBeDisabled();
  53  | 
  54  | 	// 状态筛选：只看已取消。
  55  | 	await page.getByLabel("任务状态").selectOption("cancelled");
  56  | 	await expect(page.getByText("1 条")).toBeVisible();
  57  | 	await page.getByLabel("任务状态").selectOption("running");
  58  | 	await expect(page.getByText("没有该状态的作业")).toBeVisible();
  59  | });
  60  | 
  61  | test("global task queue groups by project and batch cancels", async ({
  62  | 	page,
  63  | }) => {
  64  | 	await page.goto("/ui/");
  65  | 	const first = `QUEUE-A-${Date.now()}`;
  66  | 	await createProject(page, first);
  67  | 	await page.getByTestId("tab-jobs").click();
  68  | 	await page.getByPlaceholder("提示词 / 说明").fill("A 作业");
  69  | 	await page.getByRole("button", { name: "创建作业" }).click();
  70  | 	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
  71  | 		"queued",
  72  | 	);
  73  | 
  74  | 	const second = `QUEUE-B-${Date.now()}`;
  75  | 	await createProject(page, second);
  76  | 	await page.getByTestId("tab-jobs").click();
  77  | 	await page.getByPlaceholder("提示词 / 说明").fill("B 作业");
  78  | 	await page.getByRole("button", { name: "创建作业" }).click();
  79  | 	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
  80  | 		"queued",
  81  | 	);
  82  | 
  83  | 	await page.getByTestId("tab-jobs").click();
  84  | 	await expect(page.locator(".job-group-head", { hasText: first })).toHaveCount(
  85  | 		1,
  86  | 	);
  87  | 	await expect(
  88  | 		page.locator(".job-group-head", { hasText: second }),
  89  | 	).toHaveCount(1);
  90  | 
  91  | 	const groupA = page.locator(".job-group", { hasText: first });
  92  | 	const groupB = page.locator(".job-group", { hasText: second });
  93  | 	await groupA.getByRole("checkbox", { name: /选择作业/ }).check();
  94  | 	await groupB.getByRole("checkbox", { name: /选择作业/ }).check();
  95  | 	await page.getByRole("button", { name: "取消选中（2）" }).click();
  96  | 	await expect(page.getByText(/已取消 2 · 失败 0/)).toBeVisible();
  97  | 	await expect(groupA.getByText(/排队 0 · 运行 0/)).toBeVisible();
  98  | 	await expect(groupB.getByText(/排队 0 · 运行 0/)).toBeVisible();
  99  | });
  100 | 
  101 | test("upload the same asset twice keeps one row", async ({ page }) => {
  102 | 	await page.goto("/ui/");
  103 | 	const name = `UPLOAD-${Date.now()}`;
  104 | 	await createProject(page, name);
  105 | 
  106 | 	const png = Buffer.from(
  107 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  108 | 		"base64",
  109 | 	);
  110 | 	const file = { name: "cat.png", mimeType: "image/png", buffer: png };
  111 | 
  112 | 	await page.getByLabel("导入素材").setInputFiles(file);
  113 | 	await expect(page.locator("img.asset-thumb")).toHaveCount(1);
  114 | 	await expect
  115 | 		.poll(() =>
  116 | 			page
  117 | 				.locator("img.asset-thumb")
  118 | 				.evaluate((el) => (el as HTMLImageElement).naturalWidth),
  119 | 		)
  120 | 		.toBe(2);
  121 | 
  122 | 	await page.getByLabel("导入素材").setInputFiles(file);
  123 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  124 | });
  125 | 
  126 | test("import a .sdwpack as a new project and verify it", async ({
  127 | 	page,
  128 | 	request,
  129 | }) => {
  130 | 	const png = Buffer.from(
  131 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  132 | 		"base64",
  133 | 	);
  134 | 	const sourceName = `PACKSRC-${Date.now()}`;
> 135 | 	const created = await request.post("/api/v1/projects", {
      |                                ^ TypeError: apiRequestContext.post: Invalid URL
  136 | 		data: { name: sourceName, root_path: "/tmp/sdw-e2e-packs" },
  137 | 	});
  138 | 	const project = (await created.json()).data;
  139 | 
  140 | 	const uploaded = await request.post(
  141 | 		`/api/v1/projects/${project.id}/assets?filename=pack.png`,
  142 | 		{
  143 | 			data: png,
  144 | 			headers: { "content-type": "application/octet-stream" },
  145 | 		},
  146 | 	);
  147 | 	const assetId = (await uploaded.json()).data.id;
  148 | 
  149 | 	const timeline = await request.put(
  150 | 		`/api/v1/projects/${project.id}/timeline`,
  151 | 		{
  152 | 			data: {
  153 | 				expected_revision: 0,
  154 | 				doc: {
  155 | 					fps: 10,
  156 | 					width: 64,
  157 | 					height: 36,
  158 | 					tracks: [
  159 | 						{
  160 | 							id: "v1",
  161 | 							kind: "video",
  162 | 							clips: [
  163 | 								{
  164 | 									id: "c1",
  165 | 									asset_id: assetId,
  166 | 									start_ms: 0,
  167 | 									duration_ms: 300,
  168 | 								},
  169 | 							],
  170 | 						},
  171 | 					],
  172 | 				},
  173 | 			},
  174 | 		},
  175 | 	);
  176 | 	expect(timeline.ok()).toBeTruthy();
  177 | 
  178 | 	const packed = await request.post(`/api/v1/projects/${project.id}/packs`, {
  179 | 		data: {},
  180 | 	});
  181 | 	const pack = (await packed.json()).data;
  182 | 	const verified = await request.get(`/api/v1/packs/${pack.id}/verify`);
  183 | 	expect((await verified.json()).data.ok).toBe(true);
  184 | 
  185 | 	const file = await request.get(`/api/v1/packs/${pack.id}/file`);
  186 | 	const buffer = await file.body();
  187 | 
  188 | 	await page.goto("/ui/");
  189 | 	await page.getByTestId("tab-files").click();
  190 | 	const importedName = `PACKIMP-${Date.now()}`;
  191 | 	await page.getByLabel("导入工程名").fill(importedName);
  192 | 	await page.getByLabel("导入 .sdwpack").setInputFiles({
  193 | 		name: "project.sdwpack",
  194 | 		mimeType: "application/zip",
  195 | 		buffer,
  196 | 	});
  197 | 	await page.getByRole("button", { name: "导入工程" }).click();
  198 | 
  199 | 	await expect(page.getByTestId("project-select")).not.toHaveValue("");
  200 | 	await expect(page.locator(".editor-project")).toContainText(importedName);
  201 | 	// 导入的素材和时间轴都重建了。
  202 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  203 | 	const projects = (
  204 | 		await (await request.get("/api/v1/projects?limit=100")).json()
  205 | 	).data as Array<{ id: string; name: string }>;
  206 | 	const importedProject = projects.find((item) => item.name === importedName);
  207 | 	expect(importedProject).toBeTruthy();
  208 | 	const importedAssets = await request.get(
  209 | 		`/api/v1/projects/${must(importedProject).id}/assets`,
  210 | 	);
  211 | 	const importedAssetId = (await importedAssets.json()).data[0].id;
  212 | 	expect(importedAssetId).not.toBe(assetId);
  213 | 
  214 | 	// 导入后保留源包记录，可以在界面上逐项校验。
  215 | 	await page.getByTestId("tab-files").click();
  216 | 	await page.getByRole("button", { name: "校验" }).click();
  217 | 	await expect(page.getByText("校验通过")).toBeVisible();
  218 | 
  219 | 	// 非法文件不能导入。
  220 | 	await page.getByLabel("导入 .sdwpack").setInputFiles({
  221 | 		name: "broken.sdwpack",
  222 | 		mimeType: "application/zip",
  223 | 		buffer: Buffer.from("not-a-zip"),
  224 | 	});
  225 | 	await page.getByRole("button", { name: "导入工程" }).click();
  226 | 	await expect(page.getByText(/不是合法的 .sdwpack/)).toBeVisible();
  227 | });
  228 | 
  229 | test("search and filter assets by name, kind and review state", async ({
  230 | 	page,
  231 | }) => {
  232 | 	await page.goto("/ui/");
  233 | 	const name = `SEARCH-${Date.now()}`;
  234 | 	await createProject(page, name);
  235 | 
```