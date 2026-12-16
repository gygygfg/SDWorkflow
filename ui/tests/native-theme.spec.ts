import { expect, test } from "@playwright/test";

// 桌面壳会在页面启动前注入 window.sdwNative；界面要把 --accent 换成
// 系统强调色，并在系统换色（sdw:theme）时即时更新。浏览器里不注入时保持内置蓝。
test("desktop shell accent follows the Windows theme", async ({ page }) => {
	await page.addInitScript(() => {
		(window as unknown as { sdwNative?: unknown }).sdwNative = {
			version: 1,
			platform: "windows",
			accent: "#0078d7",
			dark: true,
		};
	});
	await page.goto("/ui/");
	await expect(page.getByRole("banner")).toBeVisible();

	const accent = () =>
		page.evaluate(() =>
			getComputedStyle(document.documentElement)
				.getPropertyValue("--accent")
				.trim(),
		);
	await expect.poll(accent).toBe("#0078d7");

	await page.evaluate(() => {
		const themeEvent = new CustomEvent("sdw:theme", {
			detail: { accent: "#c239b3", dark: true },
		});
		window.dispatchEvent(themeEvent);
	});
	await expect.poll(accent).toBe("#c239b3");
});

test("browser mode keeps the built-in accent", async ({ page }) => {
	await page.goto("/ui/");
	await expect(page.getByRole("banner")).toBeVisible();
	const accent = await page.evaluate(() =>
		getComputedStyle(document.documentElement)
			.getPropertyValue("--accent")
			.trim(),
	);
	expect(accent).toBe("#7aa2f7");
});
