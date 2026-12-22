# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/timeline-tools.spec.ts >> timeline razor, context actions, ripple delete, lock and undo work
- Location: ui/tests/timeline-tools.spec.ts:9:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  1  | import { expect, test } from "@playwright/test";
  2  | import { addAssetToTimeline, createProject } from "./helpers";
  3  | 
  4  | const PNG = Buffer.from(
  5  | 	"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  6  | 	"base64",
  7  | );
  8  | 
  9  | test("timeline razor, context actions, ripple delete, lock and undo work", async ({
  10 | 	page,
  11 | }) => {
> 12 | 	await page.goto("/ui/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  13 | 	const name = `TL-TOOLS-${Date.now()}`;
  14 | 	await createProject(page, name);
  15 | 
  16 | 	await addAssetToTimeline(page, "shot.png", PNG, 2);
  17 | 
  18 | 	const timeline = page.locator(".timeline-editor");
  19 | 	await page.keyboard.press("c");
  20 | 	await expect(timeline).toHaveClass(/razor-mode/);
  21 | 	await page.keyboard.press("v");
  22 | 	await expect(timeline).not.toHaveClass(/razor-mode/);
  23 | 
  24 | 	const firstClip = page.locator(".timeline-clip").nth(0);
  25 | 	const contextMenu = page.locator(".timeline-context");
  26 | 	await firstClip.click({ button: "right" });
  27 | 	await contextMenu.getByRole("button", { name: /复制已选片段/ }).click();
  28 | 	await expect(page.locator(".timeline-clip")).toHaveCount(3);
  29 | 
  30 | 	await firstClip.click({ button: "right" });
  31 | 	await contextMenu.getByRole("button", { name: /停用所选/ }).click();
  32 | 	await expect(firstClip).toHaveClass(/disabled/);
  33 | 	await firstClip.click({ button: "right" });
  34 | 	await contextMenu.getByRole("button", { name: /启用所选/ }).click();
  35 | 	await expect(firstClip).not.toHaveClass(/disabled/);
  36 | 
  37 | 	await page.locator(".timeline-clip").nth(1).click({ button: "right" });
  38 | 	await contextMenu.getByRole("button", { name: /波纹删除并左移/ }).click();
  39 | 	await expect(page.locator(".timeline-clip")).toHaveCount(2);
  40 | 	await page.keyboard.press("Control+z");
  41 | 	await expect(page.locator(".timeline-clip")).toHaveCount(3);
  42 | 
  43 | 	await page.getByRole("button", { name: /锁定此轨/ }).click();
  44 | 	await expect(page.locator(".timeline-lane.locked")).toHaveCount(1);
  45 | 	await expect(page.getByRole("button", { name: /解锁此轨/ })).toBeVisible();
  46 | 
  47 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  48 | 	await page.reload();
  49 | 	await expect(page.getByTestId("project-select")).not.toHaveValue("");
  50 | 	await expect(page.locator(".timeline-clip")).toHaveCount(3);
  51 | 	await expect(page.locator(".timeline-lane.locked")).toHaveCount(1);
  52 | });
  53 | 
```