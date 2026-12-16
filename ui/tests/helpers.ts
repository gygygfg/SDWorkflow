import { expect, type Page } from "@playwright/test";

/** 在已打开的 /ui/ 页面创建工程并等待编辑器就绪。 */
export async function createProject(page: Page, name: string) {
	await page.getByTestId("tab-files").click();
	await page.getByLabel("新工程").fill(name);
	await page.getByRole("button", { name: "创建工程" }).click();
	await expect(page.getByTestId("project-select")).not.toHaveValue("");
	await expect(page.locator(".editor-project")).toContainText(name);
}

/** 通过素材库的文件输入上传一张 PNG，并等待列表出现 1 条。 */
export async function uploadPngFile(page: Page, name: string, buffer: Buffer) {
	await page.getByLabel("导入素材").setInputFiles({
		name,
		mimeType: "image/png",
		buffer,
	});
	await expect(page.locator(".asset-list li")).toHaveCount(1);
}

/** 上传 PNG 并连续加入时间轴 count 次。 */
export async function addAssetToTimeline(
	page: Page,
	name: string,
	buffer: Buffer,
	count: number,
) {
	await uploadPngFile(page, name, buffer);
	const button = page.getByRole("button", { name: "加入时间轴" });
	for (let i = 0; i < count; i += 1) await button.click();
	await expect(page.locator(".timeline-clip")).toHaveCount(count);
}
