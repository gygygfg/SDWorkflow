# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/mobile-layout.spec.ts >> mobile viewport keeps the topbar readable and inside the screen
- Location: ui/tests/mobile-layout.spec.ts:5:1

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
  3  | 
  4  | // Android WebView（以及窄窗口）会把顶栏挤成竖排文字；这里守住布局回归。
  5  | test("mobile viewport keeps the topbar readable and inside the screen", async ({
  6  | 	page,
  7  | }) => {
  8  | 	await page.setViewportSize({ width: 390, height: 844 });
> 9  | 	await page.goto("/ui/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  10 | 	await expect(
  11 | 		page.getByRole("banner").getByText("SDWorkflow", { exact: true }),
  12 | 	).toBeVisible();
  13 | 
  14 | 	const brand = await page.locator(".logo").boundingBox();
  15 | 	const nav = await page.locator(".views").boundingBox();
  16 | 	const firstButton = await page.locator(".view-tab").first().boundingBox();
  17 | 	expect(brand).not.toBeNull();
  18 | 	expect(nav).not.toBeNull();
  19 | 	expect(firstButton).not.toBeNull();
  20 | 
  21 | 	// 导航单独占一行，在品牌下方。
  22 | 	expect(must(nav).y).toBeGreaterThan(must(brand).y);
  23 | 	// 按钮是横排文字，不会被压成竖条。
  24 | 	expect(must(firstButton).height).toBeLessThan(40);
  25 | 	expect(must(firstButton).width).toBeGreaterThan(40);
  26 | 	expect(must(nav).width).toBeGreaterThan(200);
  27 | 
  28 | 	const overflow = await page.evaluate(
  29 | 		() => document.documentElement.scrollWidth - window.innerWidth,
  30 | 	);
  31 | 	expect(overflow).toBeLessThanOrEqual(1);
  32 | });
  33 | 
```