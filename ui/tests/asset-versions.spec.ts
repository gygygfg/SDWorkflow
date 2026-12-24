import { expect, test } from "@playwright/test";

import { createProject } from "./helpers";

const PNG = Buffer.from(
	"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
	"base64",
);

const V2_ID = "01800000-0000-7000-8000-000000000002";

async function mockSecondVersion(page: import("@playwright/test").Page) {
	await page.route(/\/api\/v1\/assets\/[^/]+\/versions$/, async (route) => {
		const response = await route.fetch();
		const payload = (await response.json()) as {
			data?: Array<Record<string, unknown>>;
		};
		const first = payload.data?.[0];
		if (!first) {
			await route.fulfill({ response });
			return;
		}
		await route.fulfill({
			response,
			json: {
				...payload,
				data: [
					first,
					{
						...first,
						id: V2_ID,
						rel_path: "clips/version-v2.png",
						created_at: Number(first.created_at ?? 0) + 1000,
						review_state: "pending",
					},
				],
			},
		});
	});
}

test("审阅版本列表默认最后一版，修改切换后提交到所选版本", async ({
	page,
}) => {
	await mockSecondVersion(page);
	await page.goto("/ui/");
	await createProject(page, `VERSIONS-${Date.now()}`, {
		manualImportAutoApprove: false,
	});
	await page.getByLabel("导入素材").setInputFiles({
		name: "version-v1.png",
		mimeType: "image/png",
		buffer: PNG,
	});

	await expect(page.locator(".review-detail")).toBeVisible();
	await expect(page.getByTestId("review-detail-versions-v2")).toHaveAttribute(
		"aria-pressed",
		"true",
	);
	await expect(page.getByTestId("review-detail-versions-v1")).toBeVisible();
	await expect(page.getByTestId("review-detail-versions-v2")).toContainText(
		"V2",
	);

	await page
		.locator(".review-detail")
		.getByRole("button", { name: "修改", exact: true })
		.click();
	await expect(page.getByTestId("review-rework-versions-v2")).toHaveAttribute(
		"aria-pressed",
		"true",
	);
	await page.getByTestId("review-rework-versions-v1").click();
	await expect(page.getByTestId("review-rework-versions-v1")).toHaveAttribute(
		"aria-pressed",
		"true",
	);
	await expect(page.getByTestId("review-detail-versions-v1")).toHaveAttribute(
		"aria-pressed",
		"true",
	);

	await page.getByTestId("review-rework-note").fill("按 V1 的画面重做");
	await page.getByTestId("review-rework-width").fill("1280");
	const submitted = page.waitForRequest(
		(request) =>
			request.method() === "POST" &&
			/\/api\/v1\/assets\/[^/]+\/review$/.test(request.url()),
	);
	await page.getByTestId("review-rework-submit").click();
	const request = await submitted;
	expect(request.url()).not.toContain(V2_ID);
	const payload = request.postDataJSON() as {
		action?: string;
		parameters?: Record<string, unknown>;
	};
	expect(payload.action).toBe("rework");
	expect(payload.parameters).toMatchObject({ width: 1280 });
});

test("审阅详情切换版本后通过动作作用于该版本", async ({ page }) => {
	await mockSecondVersion(page);
	await page.goto("/ui/");
	await createProject(page, `VERSION-APPROVE-${Date.now()}`, {
		manualImportAutoApprove: false,
	});
	await page.getByLabel("导入素材").setInputFiles({
		name: "approve-v1.png",
		mimeType: "image/png",
		buffer: PNG,
	});

	await expect(page.getByTestId("review-detail-versions-v2")).toHaveAttribute(
		"aria-pressed",
		"true",
	);
	await page.getByTestId("review-detail-versions-v1").click();
	await expect(page.getByTestId("review-detail-versions-v1")).toHaveAttribute(
		"aria-pressed",
		"true",
	);

	const submitted = page.waitForRequest(
		(request) =>
			request.method() === "POST" &&
			/\/api\/v1\/assets\/[^/]+\/review$/.test(request.url()),
	);
	await page
		.locator(".review-detail")
		.getByRole("button", { name: "通过", exact: true })
		.click();
	const request = await submitted;
	expect(request.url()).not.toContain(V2_ID);
	expect((request.postDataJSON() as { action?: string }).action).toBe(
		"approve",
	);
});
