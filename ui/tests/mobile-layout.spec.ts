import { expect, test } from "@playwright/test";
import { must } from "../src/shared/must";
import { createProject, uploadPngFile } from "./helpers";

const PNG = Buffer.from(
	"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
	"base64",
);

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
	const sidebarToggle = await page.getByTestId("sidebar-toggle").boundingBox();
	const agentToggle = await page.getByTestId("agent-toggle").boundingBox();
	const statusbar = await page.locator(".statusbar").boundingBox();
	expect(brand).not.toBeNull();
	expect(nav).not.toBeNull();
	expect(firstButton).not.toBeNull();
	expect(sidebarToggle).not.toBeNull();
	expect(agentToggle).not.toBeNull();
	expect(statusbar).not.toBeNull();

	// 导航单独占一行，在品牌下方。
	expect(must(nav).y).toBeGreaterThan(must(brand).y);
	// 按钮是横排文字，不会被压成竖条。
	expect(must(firstButton).height).toBeLessThan(40);
	expect(must(firstButton).width).toBeGreaterThan(40);
	expect(must(nav).width).toBeGreaterThan(200);
	// 手机端保留左栏和 Agent 的明确入口，底部状态栏不把页面撑出屏幕。
	expect(must(sidebarToggle).width).toBeGreaterThanOrEqual(32);
	expect(must(sidebarToggle).height).toBeGreaterThanOrEqual(32);
	expect(must(agentToggle).width).toBeGreaterThanOrEqual(40);
	expect(must(agentToggle).height).toBeGreaterThanOrEqual(32);
	expect(must(statusbar).height).toBeLessThanOrEqual(40);
	expect(must(statusbar).y + must(statusbar).height).toBeLessThanOrEqual(844);

	const overflow = await page.evaluate(
		() => document.documentElement.scrollWidth - window.innerWidth,
	);
	expect(overflow).toBeLessThanOrEqual(1);
});

test("mobile editor uses the left drawer and keeps preview and timeline stacked", async ({
	page,
}) => {
	await page.goto("/ui/");
	await createProject(page, `MOBILE-EDITOR-${Date.now()}`);
	await page.setViewportSize({ width: 390, height: 844 });
	await uploadPngFile(page, "mobile.png", PNG);

	const sidebar = page.locator(".asset-sidebar");
	const sidebarToggle = page.getByTestId("sidebar-toggle");
	const preview = await page.locator(".preview-stage").boundingBox();
	const timeline = await page.locator(".timeline-editor").boundingBox();
	expect(preview).not.toBeNull();
	expect(timeline).not.toBeNull();
	await expect(sidebar).not.toBeInViewport();
	expect(must(timeline).y).toBeGreaterThanOrEqual(must(preview).y + must(preview).height - 1);

	await sidebarToggle.click();
	await expect(page.getByTestId("drawer-backdrop")).toBeVisible();
	await expect(sidebar).toBeInViewport();
	await page.locator(".asset-list .asset").first().click();
	await expect(page.getByTestId("drawer-backdrop")).toHaveCount(0);
	await expect(sidebar).not.toBeInViewport();
	await expect(page.locator(".timeline-editor")).toBeVisible();
	await expect(page.locator(".photo-wrap")).toHaveCount(0);

	const timelineAfter = await page.locator(".timeline-editor").boundingBox();
	expect(timelineAfter).not.toBeNull();
	expect(must(timelineAfter).height).toBeGreaterThanOrEqual(280);
	const overflow = await page.evaluate(
		() => document.documentElement.scrollWidth - window.innerWidth,
	);
	expect(overflow).toBeLessThanOrEqual(1);
});
