# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/devices.spec.ts >> pairing code, device list and revoke
- Location: ui/tests/devices.spec.ts:4:1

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
  4  | test("pairing code, device list and revoke", async ({ page, request }) => {
> 5  | 	await page.goto("/ui/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  6  | 	await page.getByTestId("tab-config").click();
  7  | 	await page.getByTestId("config-cat-devices").click();
  8  | 	await expect(page.getByText("手机配对").first()).toBeVisible();
  9  | 
  10 | 	const panel = page.locator(".mobile-pairing");
  11 | 	await expect(panel).toBeVisible();
  12 | 	await expect(panel).toContainText("手机配对");
  13 | 
  14 | 	// 生成一次性配对码：6 位数字 + 二维码（后端渲染的 SVG data URL）。
  15 | 	await panel.getByRole("button", { name: "生成配对码" }).click();
  16 | 	const code = panel.locator(".pairing-code");
  17 | 	await expect(code).toBeVisible();
  18 | 	await expect(code).toHaveText(/^\d{6}$/);
  19 | 	const qr = panel.getByAltText("配对二维码");
  20 | 	await expect(qr).toBeVisible();
  21 | 	await expect(qr).toHaveAttribute("src", /^data:image\/svg\+xml/);
  22 | 	await expect(panel).toContainText("/pair?code=");
  23 | 
  24 | 	// 用同一个码走公开的配对接口（等价于手机扫码后的兑换）。
  25 | 	const codeValue = must(await code.textContent()).trim();
  26 | 	const paired = await (
  27 | 		await request.post("/api/v1/devices/pair", {
  28 | 			data: { code: codeValue, name: "E2E 手机", platform: "android" },
  29 | 		})
  30 | 	).json();
  31 | 	expect(paired.data.token).toMatch(/^sdwdev_/);
  32 | 	expect(paired.data.https_url).toMatch(/^https:/);
  33 | 
  34 | 	// 刷新后设备出现在列表里，只显示打码前缀，不显示完整 token。
  35 | 	await panel.getByRole("button", { name: "刷新设备" }).click();
  36 | 	const row = panel.locator(".device-list li").filter({ hasText: "E2E 手机" });
  37 | 	await expect(row).toBeVisible();
  38 | 	await expect(row).toContainText("可用");
  39 | 	await expect(row.locator(".device-token")).toContainText("…");
  40 | 	await expect(page.locator("body")).not.toContainText(paired.data.token);
  41 | 
  42 | 	// 撤销后按钮禁用、状态变成已撤销。
  43 | 	await row.getByRole("button", { name: "撤销" }).click();
  44 | 	await expect(row).toContainText("已撤销");
  45 | 	await expect(row.getByRole("button", { name: "撤销" })).toBeDisabled();
  46 | 
  47 | 	// 测试实例显式关掉 P2P：面板要如实显示未就绪和原因，不能伪装成可用。
  48 | 	await expect(panel).toContainText("P2P 未就绪");
  49 | 	await expect(panel).toContainText("已关闭（SDW_P2P=0）");
  50 | 	await expect(panel).toContainText("公网中转");
  51 | });
  52 | 
```