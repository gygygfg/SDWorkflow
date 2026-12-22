import { expect, test } from "@playwright/test";

// 浏览器/Android 客户端没有桌面壳注入，始终使用内置强调色。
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
