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
	const reworkThumb = page.getByTestId("review-rework-thumb");
	await expect(reworkThumb).toBeVisible();
	await expect(reworkThumb).toHaveAttribute(
		"src",
		new RegExp(`${V2_ID}/thumb\\?w=480$`),
	);
	await page.getByTestId("review-rework-versions-v1").click();
	await expect(page.getByTestId("review-rework-versions-v1")).toHaveAttribute(
		"aria-pressed",
		"true",
	);
	await expect(reworkThumb).not.toHaveAttribute(
		"src",
		new RegExp(`${V2_ID}/thumb`),
	);
	await expect(reworkThumb).toHaveAttribute(
		"src",
		/\/api\/v1\/assets\/[^/]+\/thumb\?w=480$/,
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

test("修改弹窗的种子始终默认首版，手动修改仍提交用户值", async ({
	page,
}) => {
	let firstId = "";
	await page.route(/\/api\/v1\/assets\/([^/]+)\/versions$/, async (route) => {
		const response = await route.fetch();
		const payload = (await response.json()) as {
			data?: Array<Record<string, unknown>>;
		};
		const first = payload.data?.[0];
		if (!first) {
			await route.fulfill({ response });
			return;
		}
		firstId = String(first.id ?? "");
		await route.fulfill({
			response,
			json: {
				...payload,
				data: [
					first,
					{
						...first,
						id: V2_ID,
						rel_path: "clips/first-seed-v2.png",
						created_at: Number(first.created_at ?? 0) + 1000,
						review_state: "pending",
					},
				],
			},
		});
	});
	await page.route(/\/api\/v1\/assets\/([^/]+)\/labels$/, async (route) => {
		const id = decodeURIComponent(
			new URL(route.request().url()).pathname.split("/")[4] ?? "",
		);
		const version = id === V2_ID ? "second" : "first";
		await route.fulfill({
			status: 200,
			contentType: "application/json",
			body: JSON.stringify({
				data: [
					{
						key: "job_id",
						value: `job-${version}`,
						source: "system",
						created_at: 1,
					},
				],
				meta: { request_id: `labels-${version}` },
			}),
		});
	});
	for (const [jobId, seed] of [
		["job-first", 111],
		["job-second", 222],
	] as const) {
		await page.route(`/api/v1/jobs/${jobId}`, async (route) => {
			await route.fulfill({
				status: 200,
				contentType: "application/json",
				body: JSON.stringify({
					data: {
						id: jobId,
						project_id: "p1",
						kind: "image",
						state: "succeeded",
						attempt: 1,
						created_at: 1,
						updated_at: 1,
						input: {
							prompt: jobId === "job-first" ? "首版提示词" : "第二版提示词",
							seed,
							width: jobId === "job-first" ? 1024 : 1280,
						},
						output: {},
					},
					meta: { request_id: `job-${jobId}` },
				}),
			});
		});
	}

	await page.goto("/ui/");
	await createProject(page, `FIRST-SEED-${Date.now()}`, {
		manualImportAutoApprove: false,
	});
	await page.getByLabel("导入素材").setInputFiles({
		name: "first-seed-v1.png",
		mimeType: "image/png",
		buffer: PNG,
	});
	await expect(page.getByTestId("review-detail-versions-v2")).toHaveAttribute(
		"aria-pressed",
		"true",
	);
	await page
		.locator(".review-detail")
		.getByRole("button", { name: "修改", exact: true })
		.click();
	await expect(page.getByTestId("review-rework-seed")).toHaveValue("111");
	await page.getByTestId("review-rework-versions-v1").click();
	await expect(page.getByTestId("review-rework-seed")).toHaveValue("111");
	await expect(page.getByTestId("review-rework-width")).toHaveValue("1024");
	await page.getByTestId("review-rework-versions-v2").click();
	await expect(page.getByTestId("review-rework-width")).toHaveValue("1280");
	await expect(page.getByTestId("review-rework-seed")).toHaveValue("111");
	await expect
		.poll(() => firstId)
		.not.toBe("");

	await page.getByTestId("review-rework-seed").fill("333");
	const submitted = page.waitForRequest(
		(request) =>
			request.method() === "POST" &&
			/\/api\/v1\/assets\/[^/]+\/review$/.test(request.url()),
	);
	await page.getByTestId("review-rework-submit").click();
	const request = await submitted;
	const payload = request.postDataJSON() as {
		parameters?: Record<string, unknown>;
	};
	expect(payload.parameters).toMatchObject({ seed: 333, width: 1280 });
});
