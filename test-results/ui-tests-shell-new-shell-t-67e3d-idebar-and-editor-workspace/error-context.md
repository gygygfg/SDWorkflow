# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/shell.spec.ts >> new shell: tabs, asset sidebar and editor workspace
- Location: ui/tests/shell.spec.ts:4:1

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
  4  | test("new shell: tabs, asset sidebar and editor workspace", async ({
  5  | 	page,
  6  | }) => {
> 7  | 	await page.goto("/ui/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  8  | 
  9  | 	const name = `SMOKE-${Date.now()}`;
  10 | 	await createProject(page, name);
  11 | 	await expect(page.locator(".asset-sidebar")).toBeVisible();
  12 | 	await expect(page.locator(".upload-button")).toBeVisible();
  13 | 	await expect(page.locator(".preview-stage")).toBeVisible();
  14 | 	await expect(page.locator(".timeline-editor")).toBeVisible();
  15 | 	await expect(page.locator(".view-tab", { hasText: "Agent" })).toHaveCount(0);
  16 | 
  17 | 	// 顶部标签切换时左侧栏跟着变。
  18 | 	await page.getByTestId("tab-config").click();
  19 | 	await expect(page.locator(".config-sidebar")).toBeVisible();
  20 | 	await expect(page.getByTestId("config-cat-prompts")).toBeVisible();
  21 | 	await page.getByTestId("tab-editor").click();
  22 | 	await expect(page.locator(".asset-sidebar")).toBeVisible();
  23 | 
  24 | 	await page.screenshot({
  25 | 		path: "test-results/shell-editor.png",
  26 | 		fullPage: true,
  27 | 	});
  28 | });
  29 | 
```