import { expect, test } from "@playwright/test";

test("审阅台：切换到审阅页并显示筛选分组", async ({ page }) => {
	await page.goto("/");
	await page.click('[data-testid="tab-review"]');
	await expect(
		page.locator('[data-testid="review-filter-pending"]'),
	).toBeVisible();
	await expect(page.locator('[data-testid="review-filter-all"]')).toBeVisible();
	await expect(
		page.locator('[data-testid="review-filter-rework"]'),
	).toBeVisible();
});
