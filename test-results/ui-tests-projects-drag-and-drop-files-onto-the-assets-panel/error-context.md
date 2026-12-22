# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/projects.spec.ts >> drag and drop files onto the assets panel
- Location: ui/tests/projects.spec.ts:361:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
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
  273 | 	await page.goto("/ui/");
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
> 362 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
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
  374 | 	await expect(page.locator(".assets-panel")).toHaveClass(/drop-active/);
  375 | 
  376 | 	await page.dispatchEvent(".assets-panel", "drop", { dataTransfer });
  377 | 	await expect(page.locator(".assets-panel")).not.toHaveClass(/drop-active/);
  378 | 	await expect(page.locator(".asset-list li")).toHaveCount(2);
  379 | 	await expect(
  380 | 		page.locator('.asset-list .asset[data-kind="text"]'),
  381 | 	).toHaveCount(2);
  382 | 
  383 | 	await page.getByLabel("导入素材").setInputFiles({
  384 | 		name: "pick-3.txt",
  385 | 		mimeType: "text/plain",
  386 | 		buffer: Buffer.from("third"),
  387 | 	});
  388 | 	await expect(page.locator(".asset-list li")).toHaveCount(3);
  389 | });
  390 | 
  391 | test("add and remove an asset label", async ({ page }) => {
  392 | 	await page.goto("/ui/");
  393 | 	const name = `LABEL-${Date.now()}`;
  394 | 	await createProject(page, name);
  395 | 
  396 | 	const png = Buffer.from(
  397 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  398 | 		"base64",
  399 | 	);
  400 | 	await page.getByLabel("导入素材").setInputFiles({
  401 | 		name: "label.png",
  402 | 		mimeType: "image/png",
  403 | 		buffer: png,
  404 | 	});
  405 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  406 | 	await page.locator(".asset-list .asset").first().click();
  407 | 
  408 | 	await page.getByLabel("标签 value").fill("approved");
  409 | 	await page.getByRole("button", { name: "加标签" }).click();
  410 | 	await expect(page.getByText("review=approved")).toBeVisible();
  411 | 
  412 | 	await page.getByLabel("移除标签 review=approved").click();
  413 | 	await expect(page.getByText("review=approved")).toHaveCount(0);
  414 | 	// 自动体检标签仍在（quality=fail 来自 2x2 测试图）。
  415 | 	await expect(page.getByText("quality=fail", { exact: false })).toBeVisible();
  416 | });
  417 | 
  418 | test("review approve and reject updates state and label", async ({ page }) => {
  419 | 	await page.goto("/ui/");
  420 | 	const name = `REVIEW-${Date.now()}`;
  421 | 	await createProject(page, name);
  422 | 
  423 | 	const png = Buffer.from(
  424 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  425 | 		"base64",
  426 | 	);
  427 | 	await page.getByLabel("导入素材").setInputFiles({
  428 | 		name: "review.png",
  429 | 		mimeType: "image/png",
  430 | 		buffer: png,
  431 | 	});
  432 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  433 | 	await page.locator(".asset-list .asset").first().click();
  434 | 
  435 | 	await page.getByRole("button", { name: "通过", exact: true }).click();
  436 | 	await expect(page.locator(".asset-main").getByText("approved")).toBeVisible();
  437 | 	await expect(page.getByText("review=approved")).toBeVisible();
  438 | 
  439 | 	page.on("dialog", (dialog) => dialog.accept("构图不对"));
  440 | 	await page.getByRole("button", { name: "打回", exact: true }).click();
  441 | 	await expect(page.locator(".asset-main").getByText("rejected")).toBeVisible();
  442 | 	await expect(page.getByText("review=rejected")).toBeVisible();
  443 | });
  444 | 
  445 | test("auto quality check labels a tiny image", async ({ page }) => {
  446 | 	await page.goto("/ui/");
  447 | 	const name = `QUALITY-${Date.now()}`;
  448 | 	await createProject(page, name);
  449 | 
  450 | 	const png = Buffer.from(
  451 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  452 | 		"base64",
  453 | 	);
  454 | 	await page.getByLabel("导入素材").setInputFiles({
  455 | 		name: "tiny.png",
  456 | 		mimeType: "image/png",
  457 | 		buffer: png,
  458 | 	});
  459 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  460 | 	await expect(page.locator(".quality-badge.fail")).toHaveText("体检 fail");
  461 | 	await page.locator(".asset-list .asset").first().click();
  462 | 	await expect(page.getByText("quality=fail", { exact: false })).toBeVisible();
```