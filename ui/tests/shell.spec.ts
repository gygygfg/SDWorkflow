import { expect, test } from "@playwright/test";
import { createProject } from "./helpers";

test("new shell: tabs, asset sidebar and editor workspace", async ({
	page,
}) => {
	await page.goto("/ui/");

	const name = `SMOKE-${Date.now()}`;
	await createProject(page, name);
	await expect(page.locator(".asset-sidebar")).toBeVisible();
	await expect(page.locator(".upload-button")).toBeVisible();
	await expect(page.locator(".preview-stage")).toBeVisible();
	await expect(page.locator(".timeline-editor")).toBeVisible();
	await expect(page.locator(".view-tab", { hasText: "Agent" })).toHaveCount(0);

	// 顶部标签切换时左侧栏跟着变。
	await page.getByTestId("tab-config").click();
	await expect(page.locator(".config-sidebar")).toBeVisible();
	await expect(page.getByTestId("config-cat-creative")).toBeVisible();
	await expect(page.getByTestId("config-cat-prompts")).toHaveCount(0);
	await page.getByTestId("tab-editor").click();
	await expect(page.locator(".asset-sidebar")).toBeVisible();

	await page.screenshot({
		path: "test-results/shell-editor.png",
		fullPage: true,
	});
});
