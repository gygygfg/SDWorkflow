import { expect, test } from "@playwright/test";
import { must } from "../src/shared/must";

// Android WebView（以及窄窗口）会把顶栏挤成竖排文字；这里守住布局回归。
test("mobile viewport keeps the topbar readable and inside the screen", async ({
	page,
}) => {
	await page.setViewportSize({ width: 390, height: 844 });
	await page.goto("/ui/");
	await expect(
		page.getByRole("banner").getByText("SDWorkflow", { exact: true }),
	).toBeVisible();

	const brand = await page.locator(".logo").boundingBox();
	const nav = await page.locator(".views").boundingBox();
	const firstButton = await page.locator(".view-tab").first().boundingBox();
	expect(brand).not.toBeNull();
	expect(nav).not.toBeNull();
	expect(firstButton).not.toBeNull();

	// 导航单独占一行，在品牌下方。
	expect(must(nav).y).toBeGreaterThan(must(brand).y);
	// 按钮是横排文字，不会被压成竖条。
	expect(must(firstButton).height).toBeLessThan(40);
	expect(must(firstButton).width).toBeGreaterThan(40);
	expect(must(nav).width).toBeGreaterThan(200);

	const overflow = await page.evaluate(
		() => document.documentElement.scrollWidth - window.innerWidth,
	);
	expect(overflow).toBeLessThanOrEqual(1);
});
