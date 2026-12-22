# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/native-theme.spec.ts >> desktop shell accent follows the Windows theme
- Location: ui/tests/native-theme.spec.ts:5:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  1  | import { expect, test } from "@playwright/test";
  2  | 
  3  | // 桌面壳会在页面启动前注入 window.sdwNative；界面要把 --accent 换成
  4  | // 系统强调色，并在系统换色（sdw:theme）时即时更新。浏览器里不注入时保持内置蓝。
  5  | test("desktop shell accent follows the Windows theme", async ({ page }) => {
  6  | 	await page.addInitScript(() => {
  7  | 		(window as unknown as { sdwNative?: unknown }).sdwNative = {
  8  | 			version: 1,
  9  | 			platform: "windows",
  10 | 			accent: "#0078d7",
  11 | 			dark: true,
  12 | 		};
  13 | 	});
> 14 | 	await page.goto("/ui/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  15 | 	await expect(page.getByRole("banner")).toBeVisible();
  16 | 
  17 | 	const accent = () =>
  18 | 		page.evaluate(() =>
  19 | 			getComputedStyle(document.documentElement)
  20 | 				.getPropertyValue("--accent")
  21 | 				.trim(),
  22 | 		);
  23 | 	await expect.poll(accent).toBe("#0078d7");
  24 | 
  25 | 	await page.evaluate(() => {
  26 | 		const themeEvent = new CustomEvent("sdw:theme", {
  27 | 			detail: { accent: "#c239b3", dark: true },
  28 | 		});
  29 | 		window.dispatchEvent(themeEvent);
  30 | 	});
  31 | 	await expect.poll(accent).toBe("#c239b3");
  32 | });
  33 | 
  34 | test("browser mode keeps the built-in accent", async ({ page }) => {
  35 | 	await page.goto("/ui/");
  36 | 	await expect(page.getByRole("banner")).toBeVisible();
  37 | 	const accent = await page.evaluate(() =>
  38 | 		getComputedStyle(document.documentElement)
  39 | 			.getPropertyValue("--accent")
  40 | 			.trim(),
  41 | 	);
  42 | 	expect(accent).toBe("#7aa2f7");
  43 | });
  44 | 
```