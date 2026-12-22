# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/projects.spec.ts >> export check blocks a project without a timeline
- Location: ui/tests/projects.spec.ts:496:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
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
  463 | 	await expect(
  464 | 		page.getByText("quality_reason=too_small", { exact: false }),
  465 | 	).toBeVisible();
  466 | });
  467 | 
  468 | test("pack project and download sdwpack", async ({ page }) => {
  469 | 	await page.goto("/ui/");
  470 | 	const name = `PACK-${Date.now()}`;
  471 | 	await createProject(page, name);
  472 | 
  473 | 	const png = Buffer.from(
  474 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  475 | 		"base64",
  476 | 	);
  477 | 	await page.getByLabel("导入素材").setInputFiles({
  478 | 		name: "pack.png",
  479 | 		mimeType: "image/png",
  480 | 		buffer: png,
  481 | 	});
  482 | 	await expect(page.locator(".asset-list li")).toHaveCount(1);
  483 | 
  484 | 	await page.getByTestId("tab-files").click();
  485 | 	await page.getByRole("button", { name: "打包工程" }).click();
  486 | 	const link = page.getByRole("link", { name: "下载 .sdwpack" });
  487 | 	await expect(link).toBeVisible();
  488 | 
  489 | 	const [download] = await Promise.all([
  490 | 		page.waitForEvent("download"),
  491 | 		link.click(),
  492 | 	]);
  493 | 	expect(download.suggestedFilename()).toMatch(/\.sdwpack$/);
  494 | });
  495 | 
  496 | test("export check blocks a project without a timeline", async ({ page }) => {
> 497 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  498 | 	const name = `CHECK-${Date.now()}`;
  499 | 	await createProject(page, name);
  500 | 
  501 | 	await page.getByTestId("tab-files").click();
  502 | 	await expect(page.getByText("时间轴还没有保存")).toBeVisible();
  503 | 	await expect(page.getByRole("button", { name: "导出 MP4" })).toBeDisabled();
  504 | });
  505 | 
  506 | test("export timeline to mp4", async ({ page }) => {
  507 | 	await page.goto("/ui/");
  508 | 	const name = `EXPORT-${Date.now()}`;
  509 | 	await createProject(page, name);
  510 | 
  511 | 	const png = Buffer.from(
  512 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  513 | 		"base64",
  514 | 	);
  515 | 	await page.getByLabel("导入素材").setInputFiles({
  516 | 		name: "export.png",
  517 | 		mimeType: "image/png",
  518 | 		buffer: png,
  519 | 	});
  520 | 	await page.getByRole("button", { name: "加入时间轴" }).click();
  521 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  522 | 	await page.getByTestId("tab-files").click();
  523 | 	await expect(page.getByText("可以导出")).toBeVisible();
  524 | 
  525 | 	await page.getByRole("button", { name: "导出 MP4" }).click();
  526 | 	const link = page.getByRole("link", { name: "下载 .mp4" });
  527 | 	await expect(link).toBeVisible({ timeout: 30_000 });
  528 | 	const [download] = await Promise.all([
  529 | 		page.waitForEvent("download"),
  530 | 		link.click(),
  531 | 	]);
  532 | 	expect(download.suggestedFilename()).toMatch(/\.mp4$/);
  533 | });
  534 | 
  535 | test("export timeline to a JianYing draft zip", async ({ page }) => {
  536 | 	await page.goto("/ui/");
  537 | 	const name = `JIANYING-${Date.now()}`;
  538 | 	await createProject(page, name);
  539 | 
  540 | 	const png = Buffer.from(
  541 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  542 | 		"base64",
  543 | 	);
  544 | 	await page.getByLabel("导入素材").setInputFiles({
  545 | 		name: "jianying.png",
  546 | 		mimeType: "image/png",
  547 | 		buffer: png,
  548 | 	});
  549 | 	await page.getByRole("button", { name: "加入时间轴" }).click();
  550 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  551 | 
  552 | 	await page.getByTestId("tab-files").click();
  553 | 	await expect(page.getByText("可以导出")).toBeVisible();
  554 | 	const button = page.getByTestId("export-jianying");
  555 | 	await expect(button).toBeEnabled();
  556 | 	const [download] = await Promise.all([
  557 | 		page.waitForEvent("download"),
  558 | 		button.click(),
  559 | 	]);
  560 | 	expect(download.suggestedFilename()).toMatch(/\.zip$/);
  561 | 	await expect(page.getByText(/已生成剪映草稿/)).toBeVisible();
  562 | 	await expect(page.getByRole("link", { name: "下载 .zip" })).toBeVisible();
  563 | });
  564 | 
  565 | test("batch export selected projects", async ({ page }) => {
  566 | 	await page.goto("/ui/");
  567 | 	const name = `BATCH-${Date.now()}`;
  568 | 	await createProject(page, name);
  569 | 
  570 | 	const png = Buffer.from(
  571 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  572 | 		"base64",
  573 | 	);
  574 | 	await page.getByLabel("导入素材").setInputFiles({
  575 | 		name: "batch.png",
  576 | 		mimeType: "image/png",
  577 | 		buffer: png,
  578 | 	});
  579 | 	await page.getByRole("button", { name: "加入时间轴" }).click();
  580 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  581 | 
  582 | 	await expect(page.getByTestId("tab-exports")).toBeVisible();
  583 | 	await page.getByTestId("tab-exports").click();
  584 | 	await expect(page.getByTestId("files-tab-exports")).toHaveAttribute(
  585 | 		"aria-selected",
  586 | 		"true",
  587 | 	);
  588 | 	await expect(page.getByRole("heading", { name: "批次导出" })).toBeVisible();
  589 | 	await expect(page.getByRole("checkbox", { name })).toBeChecked();
  590 | 	await page.getByRole("button", { name: "导出选中" }).click();
  591 | 	await expect(page.getByText(/成功 1 · 失败 0/)).toBeVisible({
  592 | 		timeout: 30_000,
  593 | 	});
  594 | 	const link = page.getByRole("link", { name: "下载 .mp4" });
  595 | 	await expect(link).toBeVisible();
  596 | 	const [download] = await Promise.all([
  597 | 		page.waitForEvent("download"),
```