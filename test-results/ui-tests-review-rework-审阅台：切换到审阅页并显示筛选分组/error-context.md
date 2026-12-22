# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/review-rework.spec.ts >> 审阅台：切换到审阅页并显示筛选分组
- Location: ui/tests/review-rework.spec.ts:3:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/", waiting until "load"

```

# Test source

```ts
  1  | import { expect, test } from "@playwright/test";
  2  | 
  3  | test("审阅台：切换到审阅页并显示筛选分组", async ({ page }) => {
> 4  | 	await page.goto("/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  5  | 	await page.click('[data-testid="tab-review"]');
  6  | 	await expect(
  7  | 		page.locator('[data-testid="review-filter-pending"]'),
  8  | 	).toBeVisible();
  9  | 	await expect(page.locator('[data-testid="review-filter-all"]')).toBeVisible();
  10 | 	await expect(
  11 | 		page.locator('[data-testid="review-filter-rework"]'),
  12 | 	).toBeVisible();
  13 | });
  14 | 
```