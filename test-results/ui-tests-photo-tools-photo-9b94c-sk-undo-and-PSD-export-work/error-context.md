# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/photo-tools.spec.ts >> photo selection, shortcut guard, layer mask, undo and PSD export work
- Location: ui/tests/photo-tools.spec.ts:10:1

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
  6  | 	"iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAYAAACqaXHeAAAAZUlEQVR42u3QQREAAAQAMEkkEUx7cjh7rMAiq+ezECBAgAABAgQIECBAgAABAgQIECBAgAABAgQIECBAgAABAgQIECBAgAABAgQIECBAgAABAgQIECBAgAABAgQIECBAgAABAu5b/o8RtL8OZDcAAAAASUVORK5CYII=",
  7  | 	"base64",
  8  | );
  9  | 
  10 | test("photo selection, shortcut guard, layer mask, undo and PSD export work", async ({
  11 | 	page,
  12 | }) => {
> 13 | 	await page.goto("/ui/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  14 | 	const name = `PHOTO-TOOLS-${Date.now()}`;
  15 | 	await createProject(page, name);
  16 | 	await uploadPngFile(page, "canvas.png", PNG);
  17 | 	await page.getByRole("button", { name: "P 图" }).click();
  18 | 	await expect(page.getByTestId("photo-canvas")).toBeVisible();
  19 | 	await expect(page.locator('.pe-toolbar [data-testid^="tool-"]')).toHaveCount(
  20 | 		20,
  21 | 	);
  22 | 
  23 | 	await page.getByTestId("tool-move").click();
  24 | 	await expect(page.getByTestId("tool-move")).toHaveClass(/\bon\b/);
  25 | 	await page.keyboard.press("Control+b");
  26 | 	await expect(page.getByTestId("tool-move")).toHaveClass(/\bon\b/);
  27 | 	await page.keyboard.press("b");
  28 | 	await expect(page.getByTestId("tool-brush")).toHaveClass(/\bon\b/);
  29 | 
  30 | 	await page.keyboard.press("m");
  31 | 	await expect(page.getByTestId("tool-marquee")).toHaveClass(/\bon\b/);
  32 | 	const canvas = page.getByTestId("photo-canvas");
  33 | 	const box = await canvas.boundingBox();
  34 | 	expect(box).not.toBeNull();
  35 | 	await page.mouse.move(
  36 | 		must(box).x + must(box).width * 0.2,
  37 | 		must(box).y + must(box).height * 0.2,
  38 | 	);
  39 | 	await page.mouse.down();
  40 | 	await page.mouse.move(
  41 | 		must(box).x + must(box).width * 0.7,
  42 | 		must(box).y + must(box).height * 0.7,
  43 | 		{
  44 | 			steps: 6,
  45 | 		},
  46 | 	);
  47 | 	await page.mouse.up();
  48 | 	await expect(page.locator(".pe-status")).toContainText("选区");
  49 | 	await page.keyboard.press("Control+d");
  50 | 	await expect(page.locator(".pe-status")).toContainText("未选择");
  51 | 
  52 | 	await page.keyboard.press("b");
  53 | 	await page.mouse.move(
  54 | 		must(box).x + must(box).width * 0.35,
  55 | 		must(box).y + must(box).height * 0.35,
  56 | 	);
  57 | 	await page.mouse.down();
  58 | 	await page.mouse.move(
  59 | 		must(box).x + must(box).width * 0.65,
  60 | 		must(box).y + must(box).height * 0.55,
  61 | 		{
  62 | 			steps: 6,
  63 | 		},
  64 | 	);
  65 | 	await page.mouse.up();
  66 | 
  67 | 	const rows = page.locator(".pe-layer");
  68 | 	const before = await rows.count();
  69 | 	await page.getByTestId("layer-add").click();
  70 | 	await expect(rows).toHaveCount(before + 1);
  71 | 	await page.getByTestId("layer-mask-toggle").click();
  72 | 	await expect(page.getByTestId("layer-mask-edit")).toBeVisible();
  73 | 	await page.getByTestId("layer-mask-edit").click();
  74 | 	await expect(page.getByTestId("mask-edit-hint")).toBeVisible();
  75 | 	await page.keyboard.press("Control+z");
  76 | 	await expect(page.getByTestId("mask-edit-hint")).toHaveCount(0);
  77 | 	await page.keyboard.press("Control+Shift+z");
  78 | 	await expect(page.getByTestId("layer-mask-edit")).toBeVisible();
  79 | 
  80 | 	await page.getByTestId("photo-save-psd").click();
  81 | 	await expect(page.locator(".photo-toast")).toContainText("已保存 PSD");
  82 | });
  83 | 
```