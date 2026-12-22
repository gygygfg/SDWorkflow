# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/ui.spec.ts >> 应用加载并显示顶栏工程选择器与服务状态
- Location: ui/tests/ui.spec.ts:3:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/", waiting until "load"

```

# Test source

```ts
  1 | import { expect, test } from "@playwright/test";
  2 | 
  3 | test("应用加载并显示顶栏工程选择器与服务状态", async ({ page }) => {
> 4 | 	await page.goto("/");
    |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  5 | 	await expect(page.locator('[data-testid="project-select"]')).toBeVisible();
  6 | 	await expect(page.locator('[data-testid="stage-badge"]')).toBeVisible();
  7 | });
  8 | 
```