# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/projects.spec.ts >> add an overlay track with transform and persist it
- Location: ui/tests/projects.spec.ts:675:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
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
  606 | 	await page.goto("/ui/");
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
> 676 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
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
  707 | 	await page
  708 | 		.locator(".clip-inspector")
  709 | 		.getByLabel(/^不透明度 /)
  710 | 		.fill("0.5");
  711 | 
  712 | 	// 同一叠加轨再加一段，应该顺延而不是和上一段重叠。
  713 | 	await page.getByRole("button", { name: "加入时间轴" }).click();
  714 | 	await expect(page.locator(".timeline-clip")).toHaveCount(3);
  715 | 
  716 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  717 | 
  718 | 	await page.reload();
  719 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  720 | 	await expect(page.locator(".timeline-clip")).toHaveCount(3);
  721 | 	const persisted = page.locator(".timeline-clip").nth(1);
  722 | 	await persisted.click();
  723 | 	await expect(
  724 | 		page.locator(".clip-inspector").getByLabel(/^缩放 /),
  725 | 	).toHaveValue("0.6");
  726 | 	await expect(
  727 | 		page.locator(".clip-inspector").getByLabel(/^横向 /),
  728 | 	).toHaveValue("0.4");
  729 | 	await expect(
  730 | 		page.locator(".clip-inspector").getByLabel(/^不透明度 /),
  731 | 	).toHaveValue("0.5");
  732 | });
  733 | 
  734 | test("create a character card and compile it into a prompt", async ({
  735 | 	page,
  736 | }) => {
  737 | 	await page.goto("/ui/");
  738 | 	const name = `CHAR-${Date.now()}`;
  739 | 	await createProject(page, name);
  740 | 
  741 | 	const png = Buffer.from(
  742 | 		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  743 | 		"base64",
  744 | 	);
  745 | 	await page.getByLabel("导入素材").setInputFiles({
  746 | 		name: "ref.png",
  747 | 		mimeType: "image/png",
  748 | 		buffer: png,
  749 | 	});
  750 | 
  751 | 	await page.getByTestId("tab-config").click();
  752 | 	await page.getByTestId("config-cat-characters").click();
  753 | 	await page.getByRole("button", { name: "工程", exact: true }).click();
  754 | 	await page.getByRole("button", { name: "新建角色卡", exact: true }).click();
  755 | 	await page.getByLabel("角色名").fill("林昭");
  756 | 	await page.getByLabel("角色外貌").fill("28 岁女性，黑色风衣");
  757 | 	await page.getByLabel("角色服装").fill("湿发贴脸");
  758 | 	await page.getByLabel("一致性约束").fill("左眉有疤");
  759 | 	await page.getByRole("button", { name: "保存到项目" }).click();
  760 | 	await expect(
  761 | 		page.locator(".character-list").getByText("林昭", { exact: true }),
  762 | 	).toBeVisible();
  763 | 
  764 | 	await page.getByTestId("tab-config").click();
  765 | 	await page.getByTestId("config-cat-prompts").click();
  766 | 	await expect(page.getByRole("heading", { name: "提示词编译" })).toBeVisible();
  767 | 	await page.getByTestId("open-prompt-editor").click();
  768 | 	await page.getByLabel("角色卡 林昭").check();
  769 | 	await page.getByLabel("主体").fill("雨夜对峙");
  770 | 	await page.getByRole("button", { name: "编译提示词" }).click();
  771 | 	const positive = page.locator(".prompt-positive");
  772 | 	await expect(positive).toContainText("林昭");
  773 | 	await expect(positive).toContainText("黑色风衣");
  774 | 	await expect(positive).toContainText("湿发贴脸");
  775 | 	await expect(positive).toContainText("左眉有疤");
  776 | });
```