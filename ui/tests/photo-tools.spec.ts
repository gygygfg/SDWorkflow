import { expect, test } from "@playwright/test";

const PNG = Buffer.from(
	"iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAYAAACqaXHeAAAAZUlEQVR42u3QQREAAAQAMEkkEUx7cjh7rMAiq+ezECBAgAABAgQIECBAgAABAgQIECBAgAABAgQIECBAgAABAgQIECBAgAABAgQIECBAgAABAgQIECBAgAABAgQIECBAgAABAu5b/o8RtL8OZDcAAAAASUVORK5CYII=",
	"base64",
);

test("photo selection, shortcut guard, layer mask, undo and PSD export work", async ({
	page,
}) => {
	await page.goto("/ui/");
	const name = `PHOTO-TOOLS-${Date.now()}`;
	await page.getByTestId("tab-files").click();
	await page.getByLabel("新工程").fill(name);
	await page.getByRole("button", { name: "创建工程" }).click();
	await expect(page.getByTestId("project-select")).not.toHaveValue("");
	await page.getByLabel("导入素材").setInputFiles({
		name: "canvas.png",
		mimeType: "image/png",
		buffer: PNG,
	});
	await expect(page.locator(".asset-list li")).toHaveCount(1);
	await page.getByRole("button", { name: "P 图" }).click();
	await expect(page.getByTestId("photo-canvas")).toBeVisible();
	await expect(
		page.locator('.pe-toolbar [data-testid^="tool-"]'),
	).toHaveCount(20);

	await page.getByTestId("tool-move").click();
	await expect(page.getByTestId("tool-move")).toHaveClass(/\bon\b/);
	await page.keyboard.press("Control+b");
	await expect(page.getByTestId("tool-move")).toHaveClass(/\bon\b/);
	await page.keyboard.press("b");
	await expect(page.getByTestId("tool-brush")).toHaveClass(/\bon\b/);

	await page.keyboard.press("m");
	await expect(page.getByTestId("tool-marquee")).toHaveClass(/\bon\b/);
	const canvas = page.getByTestId("photo-canvas");
	const box = await canvas.boundingBox();
	expect(box).not.toBeNull();
	await page.mouse.move(box!.x + box!.width * 0.2, box!.y + box!.height * 0.2);
	await page.mouse.down();
	await page.mouse.move(box!.x + box!.width * 0.7, box!.y + box!.height * 0.7, {
		steps: 6,
	});
	await page.mouse.up();
	await expect(page.locator(".pe-status")).toContainText("选区");
	await page.keyboard.press("Control+d");
	await expect(page.locator(".pe-status")).toContainText("未选择");

	await page.keyboard.press("b");
	await page.mouse.move(box!.x + box!.width * 0.35, box!.y + box!.height * 0.35);
	await page.mouse.down();
	await page.mouse.move(box!.x + box!.width * 0.65, box!.y + box!.height * 0.55, {
		steps: 6,
	});
	await page.mouse.up();

	const rows = page.locator(".pe-layer");
	const before = await rows.count();
	await page.getByTestId("layer-add").click();
	await expect(rows).toHaveCount(before + 1);
	await page.getByTestId("layer-mask-toggle").click();
	await expect(page.getByTestId("layer-mask-edit")).toBeVisible();
	await page.getByTestId("layer-mask-edit").click();
	await expect(page.getByTestId("mask-edit-hint")).toBeVisible();
	await page.keyboard.press("Control+z");
	await expect(page.getByTestId("mask-edit-hint")).toHaveCount(0);
	await page.keyboard.press("Control+Shift+z");
	await expect(page.getByTestId("layer-mask-edit")).toBeVisible();

	await page.getByTestId("photo-save-psd").click();
	await expect(page.locator(".photo-toast")).toContainText("已保存 PSD");
});
