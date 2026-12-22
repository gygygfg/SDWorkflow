# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/projects.spec.ts >> agent creates a session and reports a missing model without losing the message
- Location: ui/tests/projects.spec.ts:603:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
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
  598 | 		link.click(),
  599 | 	]);
  600 | 	expect(download.suggestedFilename()).toMatch(/\.mp4$/);
  601 | });
  602 | 
  603 | test("agent creates a session and reports a missing model without losing the message", async ({
  604 | 	page,
  605 | }) => {
> 606 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  607 | 	await expect(
  608 | 		page.getByRole("complementary", { name: "Agent 聊天栏" }),
  609 | 	).toBeVisible();
  610 | 
  611 | 	await page.getByRole("button", { name: "新对话" }).click();
  612 | 	await expect(page.getByText("可以直接说：")).toBeVisible();
  613 | 
  614 | 	await page.getByPlaceholder(/输入消息/).fill("列一下工程");
  615 | 	await page.getByRole("button", { name: "发送" }).click();
  616 | 	await page.getByRole("button", { name: /Agent 过程/ }).click();
  617 | 	await expect(page.getByText(/未配置 models\/text/)).toBeVisible();
  618 | 	await expect(
  619 | 		page.locator("p.agent-content", { hasText: "列一下工程" }),
  620 | 	).toBeVisible();
  621 | });
  622 | 
  623 | test("add an asset to the timeline and autosave revision", async ({ page }) => {
  624 | 	await page.goto("/ui/");
  625 | 	const name = `TIMELINE-${Date.now()}`;
  626 | 	await createProject(page, name);
  627 | 
  628 | 	const png = Buffer.from(
  629 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  630 | 		"base64",
  631 | 	);
  632 | 	await addAssetToTimeline(page, "shot.png", png, 1);
  633 | 
  634 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  635 | 
  636 | 	await page.reload();
  637 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  638 | 	await expect(page.locator(".timeline-clip")).toHaveCount(1);
  639 | });
  640 | 
  641 | test("edit timeline duration, transition and subtitle", async ({ page }) => {
  642 | 	await page.goto("/ui/");
  643 | 	const name = `TL-EDIT-${Date.now()}`;
  644 | 	await createProject(page, name);
  645 | 
  646 | 	const png = Buffer.from(
  647 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  648 | 		"base64",
  649 | 	);
  650 | 	await addAssetToTimeline(page, "shot.png", png, 2);
  651 | 
  652 | 	// 第二个片段加淡入淡出；时长输入按秒。
  653 | 	const second = page.locator(".timeline-clip").nth(1);
  654 | 	await second.click();
  655 | 	await page.locator(".clip-inspector").getByLabel("时长").fill("2");
  656 | 	await page.locator(".clip-inspector").getByLabel("转场").selectOption("fade");
  657 | 	await expect(page.locator(".clip-inspector")).toContainText("转场");
  658 | 
  659 | 	// 字幕轨道。
  660 | 	await page.getByLabel("字幕文本").fill("第一行字幕");
  661 | 	await page.getByRole("button", { name: "+ 字幕" }).click();
  662 | 	await expect(page.locator(".timeline-row", { hasText: "字幕" })).toHaveCount(
  663 | 		1,
  664 | 	);
  665 | 	await expect(page.locator(".timeline-clip.text")).toContainText("第一行字幕");
  666 | 
  667 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  668 | 
  669 | 	await page.reload();
  670 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  671 | 	await expect(page.locator(".timeline-row")).toHaveCount(2);
  672 | 	await expect(page.locator(".timeline-clip.text")).toContainText("第一行字幕");
  673 | });
  674 | 
  675 | test("add an overlay track with transform and persist it", async ({ page }) => {
  676 | 	await page.goto("/ui/");
  677 | 	const name = `TL-OVERLAY-${Date.now()}`;
  678 | 	await createProject(page, name);
  679 | 
  680 | 	const png = Buffer.from(
  681 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  682 | 		"base64",
  683 | 	);
  684 | 	await page.getByLabel("导入素材").setInputFiles({
  685 | 		name: "overlay.png",
  686 | 		mimeType: "image/png",
  687 | 		buffer: png,
  688 | 	});
  689 | 	await page.getByRole("button", { name: "加入时间轴" }).click();
  690 | 	await expect(page.locator(".timeline-clip")).toHaveCount(1);
  691 | 
  692 | 	await page.getByRole("button", { name: "+ 视频轨" }).click();
  693 | 	await page.getByLabel("落位轨道").selectOption("v2");
  694 | 	await page.getByRole("button", { name: "加入时间轴" }).click();
  695 | 	await expect(page.locator(".timeline-clip")).toHaveCount(2);
  696 | 
  697 | 	const overlayClip = page.locator(".timeline-clip").nth(1);
  698 | 	await overlayClip.click();
  699 | 	await page
  700 | 		.locator(".clip-inspector")
  701 | 		.getByLabel(/^缩放 /)
  702 | 		.fill("0.6");
  703 | 	await page
  704 | 		.locator(".clip-inspector")
  705 | 		.getByLabel(/^横向 /)
  706 | 		.fill("0.4");
```