import { expect, test } from "@playwright/test";
import { must } from "../src/shared/must";

test("pairing code, device list and revoke", async ({ page, request }) => {
	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-devices").click();
	await expect(page.getByText("手机配对").first()).toBeVisible();

	const panel = page.locator(".mobile-pairing");
	await expect(panel).toBeVisible();
	await expect(panel).toContainText("手机配对");

	// 生成一次性配对码：6 位数字 + 二维码（后端渲染的 SVG data URL）。
	await panel.getByRole("button", { name: "生成配对码" }).click();
	const code = panel.locator(".pairing-code");
	await expect(code).toBeVisible();
	await expect(code).toHaveText(/^\d{6}$/);
	const qr = panel.getByAltText("配对二维码");
	await expect(qr).toBeVisible();
	await expect(qr).toHaveAttribute("src", /^data:image\/svg\+xml/);
	await expect(panel).toContainText("/pair?code=");

	// 用同一个码走公开的配对接口（等价于手机扫码后的兑换）。
	const codeValue = must(await code.textContent()).trim();
	const paired = await (
		await request.post("/api/v1/devices/pair", {
			data: { code: codeValue, name: "E2E 手机", platform: "android" },
		})
	).json();
	expect(paired.data.token).toMatch(/^sdwdev_/);
	expect(paired.data.https_url).toMatch(/^https:/);

	// 刷新后设备出现在列表里，只显示打码前缀，不显示完整 token。
	await panel.getByRole("button", { name: "刷新设备" }).click();
	const row = panel.locator(".device-list li").filter({ hasText: "E2E 手机" });
	await expect(row).toBeVisible();
	await expect(row).toContainText("可用");
	await expect(row.locator(".device-token")).toContainText("…");
	await expect(page.locator("body")).not.toContainText(paired.data.token);

	// 撤销后按钮禁用、状态变成已撤销。
	await row.getByRole("button", { name: "撤销" }).click();
	await expect(row).toContainText("已撤销");
	await expect(row.getByRole("button", { name: "撤销" })).toBeDisabled();

	// 测试实例显式关掉 P2P：面板要如实显示未就绪和原因，不能伪装成可用。
	await expect(panel).toContainText("P2P 未就绪");
	await expect(panel).toContainText("已关闭（SDW_P2P=0）");
	await expect(panel).toContainText("公网中转");
});
