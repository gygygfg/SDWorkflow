import { expect, test } from "@playwright/test";

import { createProject, uploadPngFile } from "./helpers";

const PNG = Buffer.from(
	"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
	"base64",
);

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

test("配置：选择手动导入后跳到审阅或自动通过", async ({ page, request }) => {
	await request.put("/api/v1/config/review/manual_import?scope=global", {
		data: { value: { auto_approve: false } },
	});
	await request.put("/api/v1/config/review/auto_check?scope=global", {
		data: { value: { enabled: false } },
	});
	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-review").click();

	const manual = page.getByTestId("manual-import-review");
	const automatic = page.getByTestId("manual-import-auto-approve");
	await expect(manual).toBeChecked();
	await automatic.click();
	await expect(automatic).toBeChecked();
	await manual.click();
	await expect(manual).toBeChecked();

	const autoCheck = page.getByTestId("review-auto-check-toggle");
	await expect(autoCheck).not.toBeChecked();
	await autoCheck.check();
	await expect(autoCheck).toBeChecked();
	await autoCheck.uncheck();
	await expect(autoCheck).not.toBeChecked();
});

test("审阅：自动检查期间显示加载遮罩", async ({ page, request }) => {
	await page.goto("/ui/");
	await createProject(page, `AUTO-CHECK-${Date.now()}`, {
		manualImportAutoApprove: false,
		reviewAutoCheck: true,
	});
	await page.getByLabel("导入素材").setInputFiles({
		name: "checking.png",
		mimeType: "image/png",
		buffer: PNG,
	});

	await expect(page.locator(".review-desk")).toBeVisible();
	const card = page.locator(".review-card.ai-checking").first();
	await expect(card).toBeVisible();
	await expect(card).toHaveAttribute("aria-busy", "true");
	await expect(card.locator(".review-checking-mask")).toContainText(
		"正在自动检查",
	);

	await request.put("/api/v1/config/review/auto_check?scope=global", {
		data: { value: { enabled: false } },
	});
});

test("修改填写准确参数、写入审阅记录并自动排队", async ({ page, request }) => {
	await page.goto("/ui/");
	const projectName = `REWORK-${Date.now()}`;
	await createProject(page, projectName, {
		manualImportAutoApprove: false,
	});
	await page.getByLabel("导入素材").setInputFiles({
		name: "rework.png",
		mimeType: "image/png",
		buffer: PNG,
	});

	await expect(page.locator(".review-desk")).toBeVisible();
	await expect(page.locator(".review-detail")).toBeVisible();
	await expect(page.locator(".review-card.picked")).toHaveCount(1);
	await page
		.locator(".review-detail")
		.getByRole("button", { name: "修改", exact: true })
		.click();

	await expect(page.getByTestId("review-rework-dialog")).toBeVisible();
	await page.getByTestId("review-rework-note").fill("重画人物并固定细节");
	await page.getByTestId("review-rework-width").fill("1920");
	await page.getByTestId("review-rework-height").fill("1080");
	await page.getByTestId("review-rework-steps").fill("30");
	await page.getByTestId("review-rework-seed").fill("42");
	await page
		.getByTestId("review-rework-advanced")
		.fill('{"denoise": 0.55}');

	const submitted = page.waitForRequest(
		(request) =>
			request.method() === "POST" &&
			/\/api\/v1\/assets\/[^/]+\/review$/.test(request.url()),
	);
	await page.getByTestId("review-rework-submit").click();
	const payload = (await submitted).postDataJSON() as {
		parameters?: Record<string, unknown>;
	};
	expect(payload.parameters).toMatchObject({
		width: 1920,
		height: 1080,
		steps: 30,
		seed: 42,
		denoise: 0.55,
	});
	await expect(page.getByTestId("review-rework-dialog")).toHaveCount(0);

	await page.getByTestId("review-filter-rework").click();
	await expect(page.locator(".review-card")).toHaveCount(1);
	await page.locator(".review-card").first().getByRole("button", { name: "详情" }).click();
	await page.locator(".review-history-params summary").click();
	await expect(
		page.locator('.review-detail input[data-field-path="width"]'),
	).toHaveValue("1920");
	await expect(
		page.locator('.review-detail input[data-field-path="denoise"]'),
	).toHaveValue("0.55");

	await page.getByTestId("queue-badge").click();
	await expect(page.locator(".jobs-desk")).toBeVisible();
	await expect(
		page
			.locator(".job-group")
			.filter({ hasText: projectName })
			.locator(".job-row .state.queued"),
	).toHaveCount(1);
});

test("修改弹窗默认填充当前素材的生成参数", async ({ page }) => {
	await page.route(/\/api\/v1\/assets\/[^/]+\/labels$/, async (route) => {
		await route.fulfill({
			status: 200,
			contentType: "application/json",
			body: JSON.stringify({
				data: [
					{
						key: "job_id",
						value: "job-default",
						source: "generation",
						created_at: 1,
					},
					{
						key: "model",
						value: "seedream-4",
						source: "generation",
						created_at: 1,
					},
				],
				meta: { request_id: "req-labels-defaults" },
			}),
		});
	});
	await page.route(/\/api\/v1\/jobs\/job-default$/, async (route) => {
		await route.fulfill({
			status: 200,
			contentType: "application/json",
			body: JSON.stringify({
				data: {
					id: "job-default",
					project_id: "p1",
					kind: "image",
					state: "succeeded",
					attempt: 1,
					created_at: 1,
					updated_at: 1,
					input: {
						prompt: "雨夜天台",
						negative: "文字水印",
						width: 768,
						height: 1280,
						denoise: 0.55,
					},
					output: {},
				},
				meta: { request_id: "req-job-defaults" },
			}),
		});
	});

	await page.goto("/ui/");
	await createProject(page, `REWORK-DEFAULTS-${Date.now()}`, {
		manualImportAutoApprove: false,
	});
	await page.getByLabel("导入素材").setInputFiles({
		name: "defaults.png",
		mimeType: "image/png",
		buffer: PNG,
	});
	await expect(page.locator(".review-detail")).toBeVisible();
	await page
		.locator(".review-detail")
		.getByRole("button", { name: "修改", exact: true })
		.click();

	await expect(page.getByTestId("review-rework-prompt")).toHaveValue("雨夜天台");
	await expect(page.getByTestId("review-rework-negative")).toHaveValue(
		"文字水印",
	);
	await expect(page.getByTestId("review-rework-width")).toHaveValue("768");
	await expect(page.getByTestId("review-rework-height")).toHaveValue("1280");
	await expect(page.getByTestId("review-rework-advanced")).toHaveValue(
		/"denoise": 0\.55/,
	);
});

test("修改弹窗可以下拉选择渠道和模型并随参数提交", async ({ page }) => {
	await page.route(/\/api\/v1\/providers\/catalog$/, async (route) => {
		await route.fulfill({
			status: 200,
			contentType: "application/json",
			body: JSON.stringify({
				data: {
					providers: [
						{
							id: "ark",
							name: "火山方舟",
							base_url: "https://ark.example/v1",
							key_env: "ARK_API_KEY",
							key_present: false,
							docs_url: "",
							summary: "",
							default_models: [],
							models: [
								{
									id: "doubao-seedream-5-0-pro-260628",
									model_type: "image",
									call_method: "openai",
									confidence: 100,
									reason: "",
									capabilities: [],
									needs_review: false,
									source: "preset",
									available: true,
								},
							],
							models_from_cache: false,
							configured_roles: [],
						},
						{
							id: "bailian",
							name: "阿里百炼",
							base_url: "https://bailian.example/v1",
							key_env: "DASHSCOPE_API_KEY",
							key_present: false,
							docs_url: "",
							summary: "",
							default_models: [],
							models: [
								{
									id: "qwen-image-2.0",
									model_type: "image",
									call_method: "bailian",
									confidence: 100,
									reason: "",
									capabilities: [],
									needs_review: false,
									source: "preset",
									available: true,
								},
							],
							models_from_cache: false,
							configured_roles: [],
						},
					],
				},
				meta: { request_id: "req-catalog" },
			}),
		});
	});

	await page.goto("/ui/");
	await createProject(page, `REWORK-MODEL-${Date.now()}`, {
		manualImportAutoApprove: false,
	});
	await page.getByLabel("导入素材").setInputFiles({
		name: "model-select.png",
		mimeType: "image/png",
		buffer: PNG,
	});
	await expect(page.locator(".review-detail")).toBeVisible();
	await page
		.locator(".review-detail")
		.getByRole("button", { name: "修改", exact: true })
		.click();
	await expect(page.getByTestId("review-rework-dialog")).toBeVisible();

	const provider = page.getByTestId("review-rework-provider");
	const model = page.getByTestId("review-rework-model");
	await expect(provider).toHaveValue("");
	await provider.selectOption("bailian");
	await expect(model).toHaveValue("qwen-image-2.0");
	await provider.selectOption("ark");
	await expect(model).toHaveValue("doubao-seedream-5-0-pro-260628");

	const submitted = page.waitForRequest(
		(request) =>
			request.method() === "POST" &&
			/\/api\/v1\/assets\/[^/]+\/review$/.test(request.url()),
	);
	await page.getByTestId("review-rework-submit").click();
	const payload = (await submitted).postDataJSON() as {
		parameters?: Record<string, unknown>;
	};
	expect(payload.parameters).toMatchObject({
		provider: "ark",
		model: "doubao-seedream-5-0-pro-260628",
	});
});

test("手动导入后按配置跳转审阅并选中，自动通过时不跳转", async ({
	page,
	request,
}) => {
	try {
		await page.goto("/ui/");
		await createProject(page, `IMPORT-REVIEW-${Date.now()}`, {
			manualImportAutoApprove: false,
		});
		await page.getByLabel("导入素材").setInputFiles({
			name: "pending.png",
			mimeType: "image/png",
			buffer: PNG,
		});
		await expect(page.locator(".review-desk")).toBeVisible();
		await expect(page.locator(".review-detail")).toBeVisible();
		await expect(page.locator(".review-card.picked")).toHaveCount(1);

		await page.goto("/ui/");
		await createProject(page, `IMPORT-APPROVED-${Date.now()}`, {
			manualImportAutoApprove: true,
		});
		await uploadPngFile(page, "approved.png", PNG);
		await expect(page.locator(".editor-content")).toBeVisible();
		await expect(page.locator(".asset-sub").first()).toContainText("approved");
	} finally {
		await request.put("/api/v1/config/review/manual_import?scope=global", {
			data: { value: { auto_approve: false } },
		});
	}
});

test("图片拖入窗口后自动导入、跳到审阅并选中", async ({ page }) => {
	await page.goto("/ui/");
	await createProject(page, `DROP-TO-REVIEW-${Date.now()}`, {
		manualImportAutoApprove: false,
	});
	const dataTransfer = await page.evaluateHandle((bytes) => {
		const dt = new DataTransfer();
		dt.items.add(
			new File([new Uint8Array(bytes)], "drop-to-review.png", {
				type: "image/png",
			}),
		);
		return dt;
	}, [...PNG]);

	await page.dispatchEvent(".editor-content", "dragover", { dataTransfer });
	await page.dispatchEvent(".editor-content", "drop", { dataTransfer });
	await expect(page.locator(".review-desk")).toBeVisible();
	await expect(page.locator(".review-detail")).toBeVisible();
	await expect(page.locator(".review-card.picked")).toHaveCount(1);
	await expect(page.locator(".review-card.picked")).toContainText(
		"drop-to-review.png",
	);
});
