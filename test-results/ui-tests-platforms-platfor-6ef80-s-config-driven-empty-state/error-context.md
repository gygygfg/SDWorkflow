# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/platforms.spec.ts >> platform page shows config-driven empty state
- Location: ui/tests/platforms.spec.ts:4:1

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
  3  | // 平台页：没有真实账号时不显示占位作品/指标；登录按钮要真的发起登录请求。
  4  | test("platform page shows config-driven empty state", async ({ page }) => {
> 5  | 	await page.goto("/ui/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  6  | 	await page.getByRole("button", { name: "平台", exact: true }).click();
  7  | 
  8  | 	await expect(
  9  | 		page.getByRole("heading", { name: "平台", exact: true }),
  10 | 	).toBeVisible();
  11 | 	await expect(page.getByText("未对真实账号验收").first()).toBeVisible();
  12 | 	await expect(
  13 | 		page.locator(".platforms-desk").getByRole("button", { name: /抖音/ }),
  14 | 	).toBeVisible();
  15 | 	await expect(
  16 | 		page.locator(".platforms-desk").getByRole("button", { name: /快手/ }),
  17 | 	).toBeVisible();
  18 | 	await expect(page.getByText(/未登录 \/ 未连接/)).toBeVisible();
  19 | 	await expect(page.getByText(/还没有同步过/)).toBeVisible();
  20 | 	await expect(page.getByText(/不会显示假作品或假指标/)).toBeVisible();
  21 | 	// 没有登录就不该出现任何指标数字（只允许 — 占位）。
  22 | 	await expect(page.locator(".platform-metric")).toHaveCount(0);
  23 | });
  24 | 
  25 | test("login button starts a real login request", async ({ page }) => {
  26 | 	await page.goto("/ui/");
  27 | 	await page.getByRole("button", { name: "平台", exact: true }).click();
  28 | 
  29 | 	const response = page.waitForResponse(
  30 | 		(resp) =>
  31 | 			resp.url().includes("/api/v1/platforms/douyin/login") &&
  32 | 			resp.request().method() === "POST",
  33 | 	);
  34 | 	await page.getByRole("button", { name: "登录", exact: true }).click();
  35 | 	const loginResponse = await response;
  36 | 	expect([202, 503]).toContain(loginResponse.status());
  37 | 
  38 | 	// 成功会显示等待扫码；本机没有图形界面/浏览器时显示明确错误，两者都必须如实。
  39 | 	await expect(
  40 | 		page.getByText("等待人工登录").or(page.getByText(/打开登录窗口失败/)),
  41 | 	).toBeVisible();
  42 | });
  43 | 
```