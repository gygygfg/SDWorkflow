# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/photo.spec.ts >> open the photo workspace, edit and export a new asset
- Location: ui/tests/photo.spec.ts:10:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  1  | import { expect, test } from "@playwright/test";
  2  | import { must } from "../src/shared/must";
  3  | import { createProject, uploadPngFile } from "./helpers";
  4  | 
  5  | const PNG = Buffer.from(
  6  | 	"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  7  | 	"base64",
  8  | );
  9  | 
  10 | test("open the photo workspace, edit and export a new asset", async ({
  11 | 	page,
  12 | }) => {
> 13 | 	await page.goto("/ui/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  14 | 	const name = `PHOTO-${Date.now()}`;
  15 | 	await createProject(page, name);
  16 | 
  17 | 	await uploadPngFile(page, "photo.png", PNG);
  18 | 
  19 | 	await page.getByRole("button", { name: "P 图" }).click();
  20 | 	await expect(page.locator(".pe")).toBeVisible();
  21 | 	await expect(page.locator(".pe canvas").first()).toBeVisible();
  22 | 	await page.screenshot({
  23 | 		path: "test-results/photo-workspace.png",
  24 | 		fullPage: true,
  25 | 	});
  26 | 
  27 | 	// 画笔工具真实落笔 + 导出为新素材。
  28 | 	await page.getByTestId("tool-brush").click();
  29 | 	const canvas = page.locator(".pe canvas").first();
  30 | 	const box = await canvas.boundingBox();
  31 | 	expect(box).not.toBeNull();
  32 | 	await page.mouse.move(
  33 | 		must(box).x + must(box).width * 0.4,
  34 | 		must(box).y + must(box).height * 0.4,
  35 | 	);
  36 | 	await page.mouse.down();
  37 | 	await page.mouse.move(
  38 | 		must(box).x + must(box).width * 0.6,
  39 | 		must(box).y + must(box).height * 0.5,
  40 | 		{
  41 | 			steps: 6,
  42 | 		},
  43 | 	);
  44 | 	await page.mouse.up();
  45 | 
  46 | 	await page.getByTestId("photo-save").click();
  47 | 	await expect(page.locator(".photo-toast")).toContainText("已导出为新素材");
  48 | 	await expect(page.locator(".asset-list li")).toHaveCount(2);
  49 | 
  50 | 	await page.getByRole("button", { name: "← 回剪辑" }).click();
  51 | 	await expect(page.locator(".pe")).toHaveCount(0);
  52 | 	await expect(page.locator(".timeline-editor")).toBeVisible();
  53 | });
  54 | 
```