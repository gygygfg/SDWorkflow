import { expect, test } from "@playwright/test";

const PNG = Buffer.from(
	"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
	"base64",
);

test("timeline razor, context actions, ripple delete, lock and undo work", async ({
	page,
}) => {
	await page.goto("/ui/");
	const name = `TL-TOOLS-${Date.now()}`;
	await page.getByTestId("tab-files").click();
	await page.getByLabel("新工程").fill(name);
	await page.getByRole("button", { name: "创建工程" }).click();
	await expect(page.getByTestId("project-select")).not.toHaveValue("");
	await expect(page.locator(".editor-project")).toContainText(name);

	await page.getByLabel("导入素材").setInputFiles({
		name: "shot.png",
		mimeType: "image/png",
		buffer: PNG,
	});
	await expect(page.locator(".asset-list li")).toHaveCount(1);
	await page.getByRole("button", { name: "加入时间轴" }).click();
	await page.getByRole("button", { name: "加入时间轴" }).click();
	await expect(page.locator(".timeline-clip")).toHaveCount(2);

	const timeline = page.locator(".timeline-editor");
	await page.keyboard.press("c");
	await expect(timeline).toHaveClass(/razor-mode/);
	await page.keyboard.press("v");
	await expect(timeline).not.toHaveClass(/razor-mode/);

	const firstClip = page.locator(".timeline-clip").nth(0);
	const contextMenu = page.locator(".timeline-context");
	await firstClip.click({ button: "right" });
	await contextMenu.getByRole("button", { name: "复制片段" }).click();
	await expect(page.locator(".timeline-clip")).toHaveCount(3);

	await firstClip.click({ button: "right" });
	await contextMenu.getByRole("button", { name: "停用片段" }).click();
	await expect(firstClip).toHaveClass(/disabled/);
	await firstClip.click({ button: "right" });
	await contextMenu.getByRole("button", { name: "启用片段" }).click();
	await expect(firstClip).not.toHaveClass(/disabled/);

	await page.locator(".timeline-clip").nth(1).click({ button: "right" });
	await contextMenu.getByRole("button", { name: "波纹删除" }).click();
	await expect(page.locator(".timeline-clip")).toHaveCount(2);
	await page.keyboard.press("Control+z");
	await expect(page.locator(".timeline-clip")).toHaveCount(3);

	await page.getByRole("button", { name: "锁定轨道" }).click();
	await expect(page.locator(".timeline-lane.locked")).toHaveCount(1);
	await expect(
		page.getByRole("button", { name: "解锁轨道" }),
	).toBeVisible();

	await page.getByTestId("editor-save").click();
	await expect(page.locator(".editor-project")).toContainText("revision 1");
	await page.reload();
	await expect(page.getByTestId("project-select")).not.toHaveValue("");
	await expect(page.locator(".timeline-clip")).toHaveCount(3);
	await expect(page.locator(".timeline-lane.locked")).toHaveCount(1);
});
