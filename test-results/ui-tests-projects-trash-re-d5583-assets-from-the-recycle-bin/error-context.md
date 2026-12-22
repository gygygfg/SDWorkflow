# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/projects.spec.ts >> trash, restore and purge assets from the recycle bin
- Location: ui/tests/projects.spec.ts:270:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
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
  236 | 	const png = Buffer.from(
  237 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  238 | 		"base64",
  239 | 	);
  240 | 	await page.getByLabel("导入素材").setInputFiles([
  241 | 		{ name: "one.png", mimeType: "image/png", buffer: png },
  242 | 		{
  243 | 			name: "two.txt",
  244 | 			mimeType: "text/plain",
  245 | 			buffer: Buffer.from("两行字幕"),
  246 | 		},
  247 | 	]);
  248 | 	await expect(page.locator(".asset-list li")).toHaveCount(2);
  249 | 
  250 | 	await page.getByLabel("搜索素材").fill("two");
  251 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  252 | 	await expect(
  253 | 		page.locator('.asset-list .asset[data-kind="text"]'),
  254 | 	).toBeVisible();
  255 | 
  256 | 	await page.getByRole("button", { name: "清除筛选" }).click();
  257 | 	await expect(page.locator(".asset-list li")).toHaveCount(2);
  258 | 
  259 | 	await page.getByLabel("素材类型").selectOption("text");
  260 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  261 | 
  262 | 	await page.getByLabel("素材类型").selectOption("all");
  263 | 	await page.getByLabel("审阅状态").selectOption("approved");
  264 | 	await expect(page.getByText("没有匹配的素材")).toBeVisible();
  265 | 
  266 | 	await page.getByRole("button", { name: "清除筛选" }).click();
  267 | 	await expect(page.locator(".asset-list li")).toHaveCount(2);
  268 | });
  269 | 
  270 | test("trash, restore and purge assets from the recycle bin", async ({
  271 | 	page,
  272 | }) => {
> 273 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  274 | 	const name = `TRASH-${Date.now()}`;
  275 | 	await createProject(page, name);
  276 | 
  277 | 	const png = Buffer.from(
  278 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  279 | 		"base64",
  280 | 	);
  281 | 	await page.getByLabel("导入素材").setInputFiles([
  282 | 		{ name: "keep.png", mimeType: "image/png", buffer: png },
  283 | 		{
  284 | 			name: "drop.png",
  285 | 			mimeType: "image/png",
  286 | 			buffer: Buffer.from(png).reverse(),
  287 | 		},
  288 | 	]);
  289 | 	await expect(page.locator(".asset-list li")).toHaveCount(2);
  290 | 
  291 | 	// 删除 = 移入回收站，普通列表消失。
  292 | 	const first = page.locator(".asset-list li").first();
  293 | 	const deletedName = (await first.locator(".asset-path").textContent()) ?? "";
  294 | 	await first.getByRole("button", { name: "删除" }).click();
  295 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  296 | 
  297 | 	await page.getByRole("button", { name: "回收站" }).click();
  298 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  299 | 	await expect(page.locator(".asset-list li .asset-path")).toHaveText(
  300 | 		deletedName,
  301 | 	);
  302 | 
  303 | 	// 恢复后回到普通列表。
  304 | 	await page.getByRole("button", { name: "恢复" }).click();
  305 | 	await expect(page.getByText("回收站是空的")).toBeVisible();
  306 | 	await page.getByRole("button", { name: "返回素材" }).click();
  307 | 	await expect(page.locator(".asset-list li")).toHaveCount(2);
  308 | 
  309 | 	// 再删一次并彻底删除（二次确认）。
  310 | 	await page
  311 | 		.locator(".asset-list li")
  312 | 		.first()
  313 | 		.getByRole("button", { name: "删除" })
  314 | 		.click();
  315 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  316 | 	await page.getByRole("button", { name: "回收站" }).click();
  317 | 	page.once("dialog", (dialog) => dialog.accept());
  318 | 	await page.getByRole("button", { name: "彻底删除" }).click();
  319 | 	await expect(page.getByText("回收站是空的")).toBeVisible();
  320 | 	await page.getByRole("button", { name: "返回素材" }).click();
  321 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  322 | });
  323 | 
  324 | test("batch review selected assets and show the summary", async ({ page }) => {
  325 | 	await page.goto("/ui/");
  326 | 	const name = `BATCH-${Date.now()}`;
  327 | 	await createProject(page, name);
  328 | 
  329 | 	const png = Buffer.from(
  330 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  331 | 		"base64",
  332 | 	);
  333 | 	await page.getByLabel("导入素材").setInputFiles([
  334 | 		{ name: "one.png", mimeType: "image/png", buffer: png },
  335 | 		{
  336 | 			name: "two.txt",
  337 | 			mimeType: "text/plain",
  338 | 			buffer: Buffer.from("剪贴板字幕"),
  339 | 		},
  340 | 	]);
  341 | 	await expect(page.locator(".asset-list li")).toHaveCount(2);
  342 | 	await expect(page.locator(".review-summary")).toContainText("待审 2");
  343 | 
  344 | 	const selects = page.locator(".asset-select");
  345 | 	await selects.nth(0).check();
  346 | 	await selects.nth(1).check();
  347 | 	await page.getByRole("button", { name: "批量通过" }).click();
  348 | 	await expect(page.getByText("已更新 2 · 失败 0")).toBeVisible();
  349 | 	await expect(page.locator(".review-summary")).toContainText("通过 2");
  350 | 	await expect(page.locator(".review-summary")).toContainText("待审 0");
  351 | 
  352 | 	await selects.nth(0).check();
  353 | 	await selects.nth(1).check();
  354 | 	page.once("dialog", (dialog) => dialog.accept("手部穿帮"));
  355 | 	await page.getByRole("button", { name: "批量打回" }).click();
  356 | 	await expect(page.getByText("已更新 2 · 失败 0")).toBeVisible();
  357 | 	await expect(page.locator(".review-summary")).toContainText("打回 2");
  358 | 	await expect(page.getByText("rejected").first()).toBeVisible();
  359 | });
  360 | 
  361 | test("drag and drop files onto the assets panel", async ({ page }) => {
  362 | 	await page.goto("/ui/");
  363 | 	const name = `DROP-${Date.now()}`;
  364 | 	await createProject(page, name);
  365 | 
  366 | 	const dataTransfer = await page.evaluateHandle(() => {
  367 | 		const dt = new DataTransfer();
  368 | 		dt.items.add(new File(["first"], "drop-1.txt", { type: "text/plain" }));
  369 | 		dt.items.add(new File(["second"], "drop-2.txt", { type: "text/plain" }));
  370 | 		return dt;
  371 | 	});
  372 | 
  373 | 	await page.dispatchEvent(".assets-panel", "dragover", { dataTransfer });
```