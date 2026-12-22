# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/adobe.spec.ts >> adobe: open PSD in photo editor, save PSD, import premiere project
- Location: ui/tests/adobe.spec.ts:8:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  1  | import { expect, test } from "@playwright/test";
  2  | import { createProject } from "./helpers";
  3  | 
  4  | /**
  5  |  * Adobe 工程链路：PSD 图层进 P 图、保存回 PSD；prproj 导入成时间轴分支。
  6  |  * 夹具都很小（1~2 KB），不依赖 Photoshop/Premiere 安装。
  7  |  */
  8  | test("adobe: open PSD in photo editor, save PSD, import premiere project", async ({
  9  | 	page,
  10 | }) => {
> 11 | 	await page.goto("/ui/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  12 | 	const name = `ADOBE-${Date.now()}`;
  13 | 	await createProject(page, name);
  14 | 	await page.getByTestId("tab-files").click();
  15 | 	await expect(page.getByTestId("open-adobe-project")).toBeVisible();
  16 | 
  17 | 	// ---- PSD：分层打开 + 保存回 PSD ----
  18 | 	await page
  19 | 		.getByTestId("adobe-file-input")
  20 | 		.setInputFiles("../fixtures/v2/adobe-two-layers.psd");
  21 | 	const dialog = page.getByTestId("adobe-open-dialog");
  22 | 	await expect(dialog).toBeVisible();
  23 | 	await expect(dialog).toContainText("2 个可编辑图层");
  24 | 	await page.getByTestId("adobe-open-photo").click();
  25 | 
  26 | 	await expect(
  27 | 		page.locator(".pe-layer-name", { hasText: "Top 图层" }),
  28 | 	).toBeVisible();
  29 | 	await expect(
  30 | 		page.locator(".pe-layer-name", { hasText: "Bottom" }),
  31 | 	).toBeVisible();
  32 | 
  33 | 	await page.getByTestId("photo-save-psd").click();
  34 | 	await expect(page.locator(".photo-toast")).toContainText("已保存 PSD");
  35 | 
  36 | 	await page.getByText("← 回剪辑").click();
  37 | 	await page.getByTestId("tab-files").click();
  38 | 
  39 | 	// ---- prproj：导入成新分支 ----
  40 | 	await page
  41 | 		.getByTestId("adobe-file-input")
  42 | 		.setInputFiles("../fixtures/v2/premiere-synthetic.prproj");
  43 | 	await expect(page.getByTestId("adobe-open-dialog")).toBeVisible();
  44 | 	await expect(page.getByTestId("adobe-open-dialog")).toContainText(
  45 | 		"Premiere (.prproj)",
  46 | 	);
  47 | 	await page.getByTestId("adobe-import-branch").click();
  48 | 	await expect(page.getByTestId("adobe-open-dialog")).toContainText(
  49 | 		"已导入分支",
  50 | 	);
  51 | 	await page.getByRole("button", { name: "去剪辑查看" }).click();
  52 | 
  53 | 	await expect(page.locator(".timeline-clip")).toHaveCount(1);
  54 | 	await expect(page.locator(".editor-bar")).toContainText("导入");
  55 | });
  56 | 
```