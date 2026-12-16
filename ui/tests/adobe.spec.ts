import { expect, test } from "@playwright/test";

/**
 * Adobe 工程链路：PSD 图层进 P 图、保存回 PSD；prproj 导入成时间轴分支。
 * 夹具都很小（1~2 KB），不依赖 Photoshop/Premiere 安装。
 */
test("adobe: open PSD in photo editor, save PSD, import premiere project", async ({
	page,
}) => {
	await page.goto("/ui/");
	const name = `ADOBE-${Date.now()}`;
	await page.getByTestId("tab-files").click();
	await page.getByLabel("新工程").fill(name);
	await page.getByRole("button", { name: "创建工程" }).click();
	await expect(page.getByTestId("project-select")).toHaveValue(/.+/);
	await page.getByTestId("tab-files").click();
	await expect(page.getByTestId("open-adobe-project")).toBeVisible();

	// ---- PSD：分层打开 + 保存回 PSD ----
	await page
		.getByTestId("adobe-file-input")
		.setInputFiles("../fixtures/v2/adobe-two-layers.psd");
	const dialog = page.getByTestId("adobe-open-dialog");
	await expect(dialog).toBeVisible();
	await expect(dialog).toContainText("2 个可编辑图层");
	await page.getByTestId("adobe-open-photo").click();

	await expect(
		page.locator(".pe-layer-name", { hasText: "Top 图层" }),
	).toBeVisible();
	await expect(
		page.locator(".pe-layer-name", { hasText: "Bottom" }),
	).toBeVisible();

	await page.getByTestId("photo-save-psd").click();
	await expect(page.locator(".photo-toast")).toContainText("已保存 PSD");

	await page.getByText("← 回剪辑").click();
	await page.getByTestId("tab-files").click();

	// ---- prproj：导入成新分支 ----
	await page
		.getByTestId("adobe-file-input")
		.setInputFiles("../fixtures/v2/premiere-synthetic.prproj");
	await expect(page.getByTestId("adobe-open-dialog")).toBeVisible();
	await expect(page.getByTestId("adobe-open-dialog")).toContainText(
		"Premiere (.prproj)",
	);
	await page.getByTestId("adobe-import-branch").click();
	await expect(page.getByTestId("adobe-open-dialog")).toContainText(
		"已导入分支",
	);
	await page.getByRole("button", { name: "去剪辑查看" }).click();

	await expect(page.locator(".timeline-clip")).toHaveCount(1);
	await expect(page.locator(".editor-bar")).toContainText("导入");
});
