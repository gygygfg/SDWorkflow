import { expect, test } from "@playwright/test";
import { must } from "../src/shared/must";
import {
	addAssetToTimeline,
	createProject,
	expandAgentProcess,
	initializeProjectStorage,
	openProjectWorkflow,
	setManualImportAutoApprove,
	setReviewAutoCheck,
} from "./helpers";

test("create a project and run a job through the UI", async ({ page }) => {
	await page.goto("/ui/");
	await expect(
		page.getByRole("banner").getByText("SDWorkflow", { exact: true }),
	).toBeVisible();

	const name = `E2E-${Date.now()}`;
	await createProject(page, name);

	await page.getByTestId("tab-jobs").click();
	await page.getByPlaceholder("提示词 / 说明").fill("一只猫在雨里");
	await page.getByRole("button", { name: "创建作业" }).click();
	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
		"queued",
	);

	await page.getByRole("button", { name: "领取" }).click();
	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
		"running",
	);

	await page.getByRole("button", { name: "完成" }).click();
	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
		"succeeded",
	);
});

test("video scene analysis shows motion evidence and degradation", async ({
	page,
}) => {
	const projectResponse = await page.request.post("/api/v1/projects", {
		data: { name: `SHOTS-${Date.now()}` },
	});
	expect(projectResponse.ok()).toBeTruthy();
	const projectId = (await projectResponse.json()).data.id as string;
	await setManualImportAutoApprove(page, true);
	await setReviewAutoCheck(page, false);

	const mp4 = Buffer.from(
		"000000186674797069736f6d0000020069736f6d69736f32617663316d703431",
		"hex",
	);
	const uploadResponse = await page.request.post(
		`/api/v1/projects/${projectId}/assets?filename=shot.mp4`,
		{
			headers: { "content-type": "application/octet-stream" },
			data: mp4,
		},
	);
	expect(uploadResponse.ok()).toBeTruthy();
	const assetId = (await uploadResponse.json()).data.id as string;

	const evidence = {
		sampled_frames: 9,
		sample_interval_s: 0.25,
		mean_luma: 84,
		mean_frame_diff: 5.25,
		changed_pixel_ratio: 0.2,
		freeze_ratio: 0,
		global_shift_x_pct_per_s: 6.3,
		global_shift_y_pct_per_s: 0,
		motion_hint: "global_shift",
	};
	let calls = 0;
	await page.route(/\/api\/v1\/assets\/[^/]+\/shots$/, async (route) => {
		calls += 1;
		const degraded = calls > 1;
		await route.fulfill({
			contentType: "application/json",
			body: JSON.stringify({
				data: {
					asset_id: assetId,
					duration_s: 7.5,
					shots: degraded
						? [
								{
									start_s: 0,
									end_s: 7.5,
									evidence: null,
								},
							]
						: [
								{
									start_s: 0,
									end_s: 3.5,
									evidence: {
										...evidence,
										mean_frame_diff: 0,
										changed_pixel_ratio: 0,
										freeze_ratio: 1,
										global_shift_x_pct_per_s: 0,
										motion_hint: "frozen",
									},
								},
								{ start_s: 3.5, end_s: 7.5, evidence },
							],
					evidence_error: degraded
						? "ffmpeg motion decoder failed"
						: null,
				},
			}),
		});
	});

	await initializeProjectStorage(page, projectId, { collapseAgent: true });
	await page.goto("/ui/");
	await expect(page.locator(".asset-list li")).toHaveCount(1);
	await page.locator(".asset-list .asset").click();
	await page.getByRole("button", { name: "逐镜头描述" }).click();
	await expect(
		page.getByText("已创建逐镜头分析作业，去任务页查看结果。"),
	).toBeVisible();
	await page.getByRole("button", { name: "场景分析" }).click();

	const panel = page.locator(".asset-shots");
	await expect(panel).toContainText("2 个镜头");
	await expect(panel).toContainText("冻结帧 100%");
	await expect(panel).toContainText("全局平移 · x +6.3%/s");

	await page.getByRole("button", { name: "场景分析" }).click();
	await expect(panel).toContainText("运动取证不可用");
	await expect(panel).toContainText("无运动证据");
	await expect(panel).toContainText("ffmpeg motion decoder failed");
});

test("cancel a queued job and filter the task list", async ({ page }) => {
	await page.goto("/ui/");
	const name = `CANCEL-${Date.now()}`;
	await createProject(page, name);

	await page.getByTestId("tab-jobs").click();
	await page.getByPlaceholder("提示词 / 说明").fill("会被取消的作业");
	await page.getByRole("button", { name: "创建作业" }).click();
	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
		"queued",
	);

	await page.getByRole("button", { name: "取消", exact: true }).click();
	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
		"cancelled",
	);

	// 终态作业不能再取消。
	await expect(
		page.getByRole("button", { name: "取消", exact: true }),
	).toBeDisabled();

	// 状态筛选：只看已取消。
	await page.getByLabel("任务状态").selectOption("cancelled");
	await expect(page.getByText("1 条")).toBeVisible();
	await page.getByLabel("任务状态").selectOption("running");
	await expect(page.getByText("没有该状态的作业")).toBeVisible();
});

test("job deletion requires a second confirmation", async ({ page }) => {
	await page.goto("/ui/");
	const name = `DELETE-JOB-${Date.now()}`;
	await createProject(page, name);

	await page.getByTestId("tab-jobs").click();
	await page.getByPlaceholder("提示词 / 说明").fill("等待删除的作业");
	await page.getByRole("button", { name: "创建作业" }).click();
	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
		"queued",
	);

	await page.getByRole("button", { name: "删除…" }).click();
	await expect(page.getByRole("button", { name: "确认删除" })).toBeVisible();
	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
		"queued",
	);
	await page.getByRole("button", { name: "确认删除" }).click();
	await expect(page.getByText("作业已删除")).toBeVisible();
	await expect(page.locator(".jobs-desk")).toContainText("没有选中的任务");
});

test("global task queue groups by project and batch cancels", async ({
	page,
}) => {
	await page.goto("/ui/");
	const first = `QUEUE-A-${Date.now()}`;
	await createProject(page, first);
	await page.getByTestId("tab-jobs").click();
	await page.getByPlaceholder("提示词 / 说明").fill("A 作业");
	await page.getByRole("button", { name: "创建作业" }).click();
	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
		"queued",
	);

	const second = `QUEUE-B-${Date.now()}`;
	await createProject(page, second);
	await page.getByTestId("tab-jobs").click();
	await page.getByPlaceholder("提示词 / 说明").fill("B 作业");
	await page.getByRole("button", { name: "创建作业" }).click();
	await expect(page.locator(".jobs-desk .desk-head .state")).toHaveText(
		"queued",
	);

	await page.getByTestId("tab-jobs").click();
	await expect(page.locator(".job-group-head", { hasText: first })).toHaveCount(
		1,
	);
	await expect(
		page.locator(".job-group-head", { hasText: second }),
	).toHaveCount(1);

	const groupA = page.locator(".job-group", { hasText: first });
	const groupB = page.locator(".job-group", { hasText: second });
	await groupA.getByRole("checkbox", { name: /选择作业/ }).check();
	await groupB.getByRole("checkbox", { name: /选择作业/ }).check();
	await page.getByRole("button", { name: "取消选中（2）" }).click();
	await expect(page.getByText(/已取消 2 · 失败 0/)).toBeVisible();
	await expect(groupA.getByText(/排队 0 · 运行 0/)).toBeVisible();
	await expect(groupB.getByText(/排队 0 · 运行 0/)).toBeVisible();
});

test("mobile job selection shows actionable batch controls above the list", async ({
	page,
}) => {
	await page.setViewportSize({ width: 390, height: 844 });
	const projectResponse = await page.request.post("/api/v1/projects", {
		data: { name: `MOBILE-JOBS-${Date.now()}` },
	});
	const projectId = (await projectResponse.json()).data.id as string;
	const jobResponse = await page.request.post("/api/v1/jobs", {
		data: {
			project_id: projectId,
			kind: "text",
			input: { prompt: "移动端多选作业" },
		},
	});
	expect(jobResponse.ok()).toBeTruthy();
	await initializeProjectStorage(page, projectId, { collapseAgent: true });
	await page.goto("/ui/");
	await page.getByTestId("tab-jobs").click();
	await page.getByRole("button", { name: "切换左栏" }).click();
	await page.getByRole("checkbox", { name: /选择作业/ }).first().check();
	const bar = page.getByTestId("jobs-batch-bar-sidebar");
	await expect(bar).toBeVisible();
	await expect(bar).toContainText("已选 1 项");
	const bounds = await bar.boundingBox();
	expect(bounds).not.toBeNull();
	expect(bounds!.y).toBeGreaterThanOrEqual(0);
	expect(bounds!.y + bounds!.height).toBeLessThanOrEqual(844);
	await bar.getByRole("button", { name: "取消选中（1）" }).click();
	await expect(page.getByText(/已取消 1 · 失败 0/)).toBeVisible();
});

test("desktop update settings only expose the desktop target", async ({
	page,
}) => {
	let submittedTarget = "";
	await page.route("**/api/v1/update/status", (route) =>
		route.fulfill({
			contentType: "application/json",
			body: JSON.stringify({
				data: {
					current_version: "2.0.0-alpha.1+local",
					configured: true,
					available: true,
					latest_version: "2.0.0-alpha.1+desktop",
					mobile: {
						version: "2.0.0-alpha.1",
						url: "https://updates.example/SDWorkflow-mobile.apk",
						sha256: "a".repeat(64),
						size: 1024,
					},
					notes: "桌面端更新",
					checked_at_ms: Date.now(),
					error: null,
					error_code: null,
				},
				meta: {},
			}),
		}),
	);
	await page.route("**/api/v1/update/apply**", async (route) => {
		submittedTarget = new URL(route.request().url()).searchParams.get("target") ?? "";
		await route.fulfill({
			contentType: "application/json",
			body: JSON.stringify({
				data: {
					started: true,
					dry_run: false,
					version: "2.0.0-alpha.1+desktop",
					signature: "valid",
				},
				meta: {},
			}),
		});
	});

	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-update").click();
	await expect(
		page.getByRole("button", { name: /更新桌面端 v2\.0\.0-alpha\.1\+desktop/ }),
	).toBeVisible();
	await expect(
		page.getByRole("button", { name: /更新移动端/ }),
	).toHaveCount(0);
	await page
		.getByRole("button", { name: /更新桌面端 v2\.0\.0-alpha\.1\+desktop/ })
		.click();
	await expect.poll(() => submittedTarget).toBe("desktop");
	await expect(page.getByRole("button", { name: "安装中…" })).toBeVisible();
	await expect(
		page.getByRole("button", { name: /更新桌面端 v/ }),
	).toHaveCount(0);
});

test("mobile update settings can update desktop and itself", async ({
	page,
}) => {
	await page.addInitScript(() => {
		const host = window as unknown as {
			__mobileUpdates?: string[];
			SDWorkflowAndroid?: { downloadMobileUpdate: (url: string) => void };
		};
		host.__mobileUpdates = [];
		host.SDWorkflowAndroid = {
			downloadMobileUpdate: (url) => host.__mobileUpdates!.push(url),
		};
	});
	const submittedTargets: string[] = [];
	await page.route("**/api/v1/update/status", (route) =>
		route.fulfill({
			contentType: "application/json",
			body: JSON.stringify({
				data: {
					current_version: "2.0.0-alpha.1+local",
					configured: true,
					available: true,
					latest_version: "2.0.0-alpha.1+desktop",
					mobile: {
						version: "2.0.0-alpha.1",
						url: "https://updates.example/SDWorkflow-mobile.apk",
						sha256: "a".repeat(64),
						size: 1024,
					},
					notes: "桌面端与移动端更新",
					checked_at_ms: Date.now(),
					error: null,
					error_code: null,
				},
				meta: {},
			}),
		}),
	);
	let releaseDesktop!: () => void;
	const desktopGate = new Promise<void>((resolve) => {
		releaseDesktop = resolve;
	});
	await page.route("**/api/v1/update/apply**", async (route) => {
		const target =
			new URL(route.request().url()).searchParams.get("target") ?? "";
		submittedTargets.push(target);
		if (target === "desktop") await desktopGate;
		await route.fulfill({
			contentType: "application/json",
			body: JSON.stringify({
				data: {
					started: true,
					dry_run: false,
					version: "2.0.0-alpha.1",
					signature: target === "desktop" ? "valid" : "mobile_apk",
				},
				meta: {},
			}),
		});
	});

	const projectResponse = await page.request.post("/api/v1/projects", {
		data: { name: `UPDATE-UI-${Date.now()}` },
	});
	expect(projectResponse.ok()).toBeTruthy();
	const projectId = (await projectResponse.json()).data.id as string;
	await initializeProjectStorage(page, projectId, { collapseAgent: true });
	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-update").click();
	await expect(
		page.getByRole("button", { name: /更新桌面端 v2\.0\.0-alpha\.1\+desktop/ }),
	).toBeVisible();
	await expect(
		page.getByRole("button", { name: /更新移动端 v2\.0\.0-alpha\.1/ }),
	).toBeVisible();
	await page
		.getByRole("button", { name: /更新桌面端 v2\.0\.0-alpha\.1\+desktop/ })
		.click();
	await expect.poll(() => submittedTargets).toEqual(["desktop"]);
	await expect(page.getByRole("button", { name: "下载中…" })).toBeDisabled();
	await expect(
		page.getByRole("button", { name: /更新移动端 v2\.0\.0-alpha\.1/ }),
	).toBeEnabled();
	await page.getByRole("button", { name: /更新移动端 v2\.0\.0-alpha\.1/ }).click();
	await expect.poll(() => submittedTargets).toEqual(["desktop", "mobile"]);
	await expect
		.poll(() =>
			page.evaluate(
				() =>
					(
						window as unknown as {
							__mobileUpdates?: string[];
						}
					).__mobileUpdates ?? [],
			),
		)
		.toEqual(["https://updates.example/SDWorkflow-mobile.apk"]);
	await expect(page.getByRole("button", { name: "安装中…" })).toHaveCount(1);
	releaseDesktop();
	// 两个独立按钮和一键更新按钮都进入安装态。
	await expect(page.getByRole("button", { name: "安装中…" })).toHaveCount(3);
	await expect(
		page.getByRole("button", { name: /更新桌面端 v|更新移动端 v/ }),
	).toHaveCount(0);
});

test("update status errors are visible and can be retried", async ({ page }) => {
	let requests = 0;
	await page.route("**/api/v1/update/status", (route) => {
		requests += 1;
		if (requests === 1) {
			return route.fulfill({
				status: 403,
				contentType: "application/json",
				body: JSON.stringify({
					error: {
						code: "relay_forbidden",
						message: "该接口只在桌面本机可用",
					},
				}),
			});
		}
		return route.fulfill({
			contentType: "application/json",
			body: JSON.stringify({
				data: {
					current_version: "2.0.0-alpha.1+local",
					configured: true,
					available: false,
					latest_version: null,
					mobile: {
						version: "2.0.0-alpha.1",
						url: "https://updates.example/SDWorkflow-mobile.apk",
						sha256: "a".repeat(64),
						size: 1024,
					},
					notes: null,
					checked_at_ms: Date.now(),
					error: null,
					error_code: null,
				},
				meta: {},
			}),
		});
	});

	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-update").click();
	await expect(page.getByText("该接口只在桌面本机可用")).toBeVisible();
	await expect(page.getByText("加载更新状态…")).toHaveCount(0);
	await page.getByRole("button", { name: "重试加载" }).click();
	await expect(page.getByText("桌面端已经是最新版本")).toBeVisible();
	await expect(
		page.getByRole("button", { name: /更新移动端/ }),
	).toHaveCount(0);
});

test("upload the same asset twice keeps one row", async ({ page }) => {
	await page.goto("/ui/");
	const name = `UPLOAD-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	const file = { name: "cat.png", mimeType: "image/png", buffer: png };

	await page.getByLabel("导入素材").setInputFiles(file);
	await expect(page.locator("img.asset-thumb")).toHaveCount(1);
	await expect
		.poll(() =>
			page
				.locator("img.asset-thumb")
				.evaluate((el) => (el as HTMLImageElement).naturalWidth),
		)
		.toBe(2);

	await page.getByLabel("导入素材").setInputFiles(file);
	await expect(page.locator(".asset-list li")).toHaveCount(1);
});

test("import a .sdwpack as a new project and verify it", async ({
	page,
	request,
}) => {
	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	const sourceName = `PACKSRC-${Date.now()}`;
	const created = await request.post("/api/v1/projects", {
		data: { name: sourceName, root_path: "/tmp/sdw-e2e-packs" },
	});
	const project = (await created.json()).data;

	const uploaded = await request.post(
		`/api/v1/projects/${project.id}/assets?filename=pack.png`,
		{
			data: png,
			headers: { "content-type": "application/octet-stream" },
		},
	);
	const assetId = (await uploaded.json()).data.id;

	const timeline = await request.put(
		`/api/v1/projects/${project.id}/timeline`,
		{
			data: {
				expected_revision: 0,
				doc: {
					fps: 10,
					width: 64,
					height: 36,
					tracks: [
						{
							id: "v1",
							kind: "video",
							clips: [
								{
									id: "c1",
									asset_id: assetId,
									start_ms: 0,
									duration_ms: 300,
								},
							],
						},
					],
				},
			},
		},
	);
	expect(timeline.ok()).toBeTruthy();

	const packed = await request.post(`/api/v1/projects/${project.id}/packs`, {
		data: {},
	});
	const pack = (await packed.json()).data;
	const verified = await request.get(`/api/v1/packs/${pack.id}/verify`);
	expect((await verified.json()).data.ok).toBe(true);

	const file = await request.get(`/api/v1/packs/${pack.id}/file`);
	const buffer = await file.body();

	await page.goto("/ui/");
	await page.getByTestId("tab-files").click();
	const importedName = `PACKIMP-${Date.now()}`;
	await page.getByLabel("导入工程名").fill(importedName);
	await page.getByLabel("导入 .sdwpack").setInputFiles({
		name: "project.sdwpack",
		mimeType: "application/zip",
		buffer,
	});
	await page.getByRole("button", { name: "导入工程" }).click();

	await expect(page.getByTestId("project-select")).not.toHaveValue("");
	await expect(page.locator(".editor-project")).toContainText(importedName);
	// 导入的素材和时间轴都重建了。
	await expect(page.locator(".asset-list li")).toHaveCount(1);
	const projects = (
		await (await request.get("/api/v1/projects?limit=100")).json()
	).data as Array<{ id: string; name: string }>;
	const importedProject = projects.find((item) => item.name === importedName);
	expect(importedProject).toBeTruthy();
	const importedAssets = await request.get(
		`/api/v1/projects/${must(importedProject).id}/assets`,
	);
	const importedAssetId = (await importedAssets.json()).data[0].id;
	expect(importedAssetId).not.toBe(assetId);

	// 导入后保留源包记录，可以在界面上逐项校验。
	await page.getByTestId("tab-files").click();
	await page.getByRole("button", { name: "校验" }).click();
	await expect(page.getByText("校验通过")).toBeVisible();

	// 非法文件不能导入。
	await page.getByLabel("导入 .sdwpack").setInputFiles({
		name: "broken.sdwpack",
		mimeType: "application/zip",
		buffer: Buffer.from("not-a-zip"),
	});
	await page.getByRole("button", { name: "导入工程" }).click();
	await expect(page.getByText(/不是合法的 .sdwpack/)).toBeVisible();
});

test("search and filter assets by name, kind and review state", async ({
	page,
}) => {
	await page.goto("/ui/");
	const name = `SEARCH-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await page.getByLabel("导入素材").setInputFiles([
		{ name: "one.png", mimeType: "image/png", buffer: png },
		{
			name: "two.txt",
			mimeType: "text/plain",
			buffer: Buffer.from("两行字幕"),
		},
	]);
	await page.getByTestId("tab-editor").click();
	await expect(page.locator(".asset-list li")).toHaveCount(2);

	await page.getByLabel("搜索素材").fill("two");
	await expect(page.locator(".asset-list li")).toHaveCount(1);
	await expect(
		page.locator('.asset-list .asset[data-kind="text"]'),
	).toBeVisible();

	await page.getByRole("button", { name: "清除筛选" }).click();
	await expect(page.locator(".asset-list li")).toHaveCount(2);

	await page.getByLabel("素材类型").selectOption("text");
	await expect(page.locator(".asset-list li")).toHaveCount(1);

	await page.getByLabel("素材类型").selectOption("all");
	await page.getByLabel("审阅状态").selectOption("approved");
	await expect(page.locator(".asset-list li")).toHaveCount(2);
	await page.getByLabel("审阅状态").selectOption("rejected");
	await expect(page.getByText("没有匹配的素材")).toBeVisible();

	await page.getByRole("button", { name: "清除筛选" }).click();
	await expect(page.locator(".asset-list li")).toHaveCount(2);
});

test("trash, restore and purge assets from the recycle bin", async ({
	page,
}) => {
	await page.goto("/ui/");
	const name = `TRASH-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await page.getByLabel("导入素材").setInputFiles([
		{ name: "keep.png", mimeType: "image/png", buffer: png },
		{
			name: "drop.png",
			mimeType: "image/png",
			buffer: Buffer.from(png).reverse(),
		},
	]);
	await expect(page.locator(".asset-list li")).toHaveCount(2);

	// 删除 = 移入回收站，普通列表消失。
	const first = page.locator(".asset-list li").first();
	const deletedName = (await first.locator(".asset-path").textContent()) ?? "";
	await first.getByRole("button", { name: "删除" }).click();
	await expect(page.locator(".asset-list li")).toHaveCount(1);

	await page.getByRole("button", { name: "回收站" }).click();
	await expect(page.locator(".asset-list li")).toHaveCount(1);
	await expect(page.locator(".asset-list li .asset-path")).toHaveText(
		deletedName,
	);

	// 恢复后回到普通列表。
	await page.getByRole("button", { name: "恢复" }).click();
	await expect(page.getByText("回收站是空的")).toBeVisible();
	await page.getByRole("button", { name: "返回素材" }).click();
	await expect(page.locator(".asset-list li")).toHaveCount(2);

	// 再删一次并彻底删除（二次确认）。
	await page
		.locator(".asset-list li")
		.first()
		.getByRole("button", { name: "删除" })
		.click();
	await expect(page.locator(".asset-list li")).toHaveCount(1);
	await page.getByRole("button", { name: "回收站" }).click();
	page.once("dialog", (dialog) => dialog.accept());
	await page.getByRole("button", { name: "彻底删除" }).click();
	await expect(page.getByText("回收站是空的")).toBeVisible();
	await page.getByRole("button", { name: "返回素材" }).click();
	await expect(page.locator(".asset-list li")).toHaveCount(1);
});

test("batch review selected assets and show the summary", async ({ page }) => {
	await page.goto("/ui/");
	const name = `BATCH-${Date.now()}`;
	await createProject(page, name, { manualImportAutoApprove: false });

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await page.getByLabel("导入素材").setInputFiles([
		{ name: "one.png", mimeType: "image/png", buffer: png },
		{
			name: "two.txt",
			mimeType: "text/plain",
			buffer: Buffer.from("剪贴板字幕"),
		},
	]);
	await expect(page.locator(".review-desk")).toBeVisible();
	await expect(page.locator(".review-card")).toHaveCount(2);
	await expect(
		page.getByTestId("review-filter-pending").locator("b"),
	).toHaveText("2");

	await page.getByRole("button", { name: "全选", exact: true }).click();
	await expect(page.locator('.review-card input[type="checkbox"]:checked')).toHaveCount(2);
	await page.getByRole("button", { name: "批量通过", exact: true }).click();
	await expect(
		page.getByTestId("review-filter-approved").locator("b"),
	).toHaveText("2");
	await expect(
		page.getByTestId("review-filter-pending").locator("b"),
	).toHaveText("0");

	await page.getByTestId("review-filter-approved").click();
	await expect(page.locator(".review-card")).toHaveCount(2);
	await page.getByRole("button", { name: "全选", exact: true }).click();
	await expect(page.locator('.review-card input[type="checkbox"]:checked')).toHaveCount(2);
	await page.getByRole("button", { name: "批量打回", exact: true }).click();
	await expect(
		page.getByTestId("review-filter-rejected").locator("b"),
	).toHaveText("2");
	await page.getByTestId("review-filter-rejected").click();
	await expect(page.locator(".review-state.rejected")).toHaveCount(2);
});

test("drag and drop files onto the assets panel", async ({ page }) => {
	await page.goto("/ui/");
	const name = `DROP-${Date.now()}`;
	await createProject(page, name);

	const dataTransfer = await page.evaluateHandle(() => {
		const dt = new DataTransfer();
		dt.items.add(new File(["first"], "drop-1.txt", { type: "text/plain" }));
		dt.items.add(new File(["second"], "drop-2.txt", { type: "text/plain" }));
		return dt;
	});

	await page.dispatchEvent(".assets-panel", "dragover", { dataTransfer });
	await expect(page.locator(".assets-panel")).toHaveClass(/drop-active/);

	await page.dispatchEvent(".assets-panel", "drop", { dataTransfer });
	await expect(page.locator(".assets-panel")).not.toHaveClass(/drop-active/);
	await expect(page.locator(".asset-list li")).toHaveCount(2);
	await expect(
		page.locator('.asset-list .asset[data-kind="text"]'),
	).toHaveCount(2);

	await page.getByLabel("导入素材").setInputFiles({
		name: "pick-3.txt",
		mimeType: "text/plain",
		buffer: Buffer.from("third"),
	});
	await expect(page.locator(".asset-list li")).toHaveCount(3);
});

test("asset labels are system managed and read only", async ({ page }) => {
	await page.goto("/ui/");
	const name = `LABEL-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await page.getByLabel("导入素材").setInputFiles({
		name: "label.png",
		mimeType: "image/png",
		buffer: png,
	});
	await expect(page.locator(".asset-list li")).toHaveCount(1);
	await page.locator(".asset-list .asset").first().click();

	// 系统自动写入导入参数与体检标签，界面只展示，不提供手工增删。
	await expect(page.getByText("name=label.png", { exact: false })).toBeVisible();
	await expect(page.getByText("quality=fail", { exact: false })).toBeVisible();
	await expect(page.getByLabel("标签 key")).toHaveCount(0);
	await expect(page.getByLabel("标签 value")).toHaveCount(0);
	await expect(page.getByRole("button", { name: "加标签" })).toHaveCount(0);
	await expect(page.locator(".chip-x")).toHaveCount(0);
});

test("review approve and reject updates state and label", async ({ page }) => {
	await page.goto("/ui/");
	const name = `REVIEW-${Date.now()}`;
	await createProject(page, name, { manualImportAutoApprove: false });

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await page.getByLabel("导入素材").setInputFiles({
		name: "review.png",
		mimeType: "image/png",
		buffer: png,
	});
	await expect(page.locator(".review-desk")).toBeVisible();
	await expect(page.locator(".review-card")).toHaveCount(1);
	await page.locator(".review-detail").getByRole("button", { name: "通过", exact: true }).click();
	await expect(
		page.getByTestId("review-filter-approved").locator("b"),
	).toHaveText("1");
	await page.getByTestId("review-filter-approved").click();
	await expect(page.locator(".review-state.approved")).toHaveText("approved");
	await expect(page.getByText("review=approved")).toBeVisible();
	await expect(
		page.locator(".review-card").getByRole("button", { name: "通过", exact: true }),
	).toHaveCount(0);
	await expect(
		page.locator(".review-card").getByRole("button", { name: "打回", exact: true }),
	).toBeVisible();

	await page
		.locator(".review-card")
		.getByRole("button", { name: "打回", exact: true })
		.click();
	await expect(
		page.getByTestId("review-filter-rejected").locator("b"),
	).toHaveText("1");
	await page.getByTestId("review-filter-rejected").click();
	await expect(page.locator(".review-state.rejected")).toHaveText("rejected");
	await expect(page.getByText("review=rejected")).toBeVisible();
	await expect(
		page.locator(".review-card").getByRole("button", { name: "打回", exact: true }),
	).toHaveCount(0);
	await expect(
		page.locator(".review-card").getByRole("button", { name: "通过", exact: true }),
	).toBeVisible();
});

test("auto quality check labels a tiny image", async ({ page }) => {
	await page.goto("/ui/");
	const name = `QUALITY-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await page.getByLabel("导入素材").setInputFiles({
		name: "tiny.png",
		mimeType: "image/png",
		buffer: png,
	});
	await expect(page.locator(".asset-list li")).toHaveCount(1);
	await expect(page.locator(".quality-badge.fail")).toHaveText("体检 fail");
	await page.locator(".asset-list .asset").first().click();
	await expect(page.getByText("quality=fail", { exact: false })).toBeVisible();
	await expect(
		page.getByText("quality_reason=too_small", { exact: false }),
	).toBeVisible();
});

test("pack project and download sdwpack", async ({ page }) => {
	await page.goto("/ui/");
	const name = `PACK-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await page.getByLabel("导入素材").setInputFiles({
		name: "pack.png",
		mimeType: "image/png",
		buffer: png,
	});
	await expect(page.locator(".asset-list li")).toHaveCount(1);

	await page.getByTestId("tab-files").click();
	await page.getByRole("button", { name: "打包工程" }).click();
	const link = page.getByRole("link", { name: "下载 .sdwpack" });
	await expect(link).toBeVisible();

	const [download] = await Promise.all([
		page.waitForEvent("download"),
		link.click(),
	]);
	expect(download.suggestedFilename()).toMatch(/\.sdwpack$/);
});

test("export check blocks a project without a timeline", async ({ page }) => {
	await page.goto("/ui/");
	const name = `CHECK-${Date.now()}`;
	await createProject(page, name);

	await page.getByTestId("tab-files").click();
	await expect(page.getByText("时间轴还没有保存")).toBeVisible();
	await expect(page.getByRole("button", { name: "导出 MP4" })).toBeDisabled();
});

test("export timeline to mp4", async ({ page }) => {
	await page.goto("/ui/");
	const name = `EXPORT-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await page.getByLabel("导入素材").setInputFiles({
		name: "export.png",
		mimeType: "image/png",
		buffer: png,
	});
	await page.getByRole("button", { name: "加入时间轴" }).click();
	await expect(page.locator(".editor-project")).toContainText("revision 1");
	await page.getByTestId("tab-files").click();
	await expect(page.getByText("可以导出")).toBeVisible();

	await page.getByRole("button", { name: "导出 MP4" }).click();
	const link = page.getByRole("link", { name: "下载 .mp4" });
	await expect(link).toBeVisible({ timeout: 30_000 });
	const [download] = await Promise.all([
		page.waitForEvent("download"),
		link.click(),
	]);
	expect(download.suggestedFilename()).toMatch(/\.mp4$/);
});

test("export timeline to a JianYing draft zip", async ({ page }) => {
	await page.goto("/ui/");
	const name = `JIANYING-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await page.getByLabel("导入素材").setInputFiles({
		name: "jianying.png",
		mimeType: "image/png",
		buffer: png,
	});
	await page.getByRole("button", { name: "加入时间轴" }).click();
	await expect(page.locator(".editor-project")).toContainText("revision 1");

	await page.getByTestId("tab-files").click();
	await expect(page.getByText("可以导出")).toBeVisible();
	const button = page.getByTestId("export-jianying");
	await expect(button).toBeEnabled();
	const [download] = await Promise.all([
		page.waitForEvent("download"),
		button.click(),
	]);
	expect(download.suggestedFilename()).toMatch(/\.zip$/);
	await expect(page.getByText(/已生成剪映草稿/)).toBeVisible();
	await expect(page.getByRole("link", { name: "下载 .zip" })).toBeVisible();
});

test("batch export selected projects", async ({ page }) => {
	await page.goto("/ui/");
	const name = `BATCH-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await page.getByLabel("导入素材").setInputFiles({
		name: "batch.png",
		mimeType: "image/png",
		buffer: png,
	});
	await page.getByRole("button", { name: "加入时间轴" }).click();
	await expect(page.locator(".editor-project")).toContainText("revision 1");

	await expect(page.getByTestId("tab-exports")).toBeVisible();
	await page.getByTestId("tab-exports").click();
	await expect(page.getByTestId("files-tab-exports")).toHaveAttribute(
		"aria-selected",
		"true",
	);
	await expect(page.getByRole("heading", { name: "批次导出" })).toBeVisible();
	await expect(page.getByRole("checkbox", { name })).toBeChecked();
	await page.getByRole("button", { name: "导出选中" }).click();
	await expect(page.getByText(/成功 1 · 失败 0/)).toBeVisible({
		timeout: 30_000,
	});
	const link = page.getByRole("link", { name: "下载 .mp4" });
	await expect(link).toBeVisible();
	const [download] = await Promise.all([
		page.waitForEvent("download"),
		link.click(),
	]);
	expect(download.suggestedFilename()).toMatch(/\.mp4$/);
});

test("agent creates a session and reports a missing model without losing the message", async ({
	page,
}) => {
	await page.goto("/ui/");
	await createProject(page, `AGENT-${Date.now()}`);
	await expect(
		page.getByRole("complementary", { name: "Agent 聊天栏" }),
	).toBeVisible();

	await page.getByRole("button", { name: "新对话" }).click();
	await expect(page.getByText("可以直接说：")).toBeVisible();

	await page.getByPlaceholder(/输入消息/).fill("列出当前素材");
	await page.getByRole("button", { name: "发送" }).click();
	await expandAgentProcess(page);
	await expect(page.getByText(/未配置 models\/text/)).toBeVisible();
	await expect(
		page.locator(".agent-content", { hasText: "列出当前素材" }),
	).toBeVisible();
});

test("add an asset to the timeline and autosave revision", async ({ page }) => {
	await page.goto("/ui/");
	const name = `TIMELINE-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await addAssetToTimeline(page, "shot.png", png, 1);

	await expect(page.locator(".editor-project")).toContainText("revision 1");

	await page.reload();
	await expect(page.locator(".editor-project")).toContainText("revision 1");
	await expect(page.locator(".timeline-clip")).toHaveCount(1);
});

test("edit timeline duration, transition and subtitle", async ({ page }) => {
	await page.goto("/ui/");
	const name = `TL-EDIT-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await addAssetToTimeline(page, "shot.png", png, 2);

	// 第二个片段加淡入淡出；时长输入按秒。
	const second = page.locator(".timeline-clip").nth(1);
	await second.click();
	await page.locator(".clip-inspector").getByLabel("时长").fill("2");
	await page.locator(".clip-inspector").getByLabel("转场").selectOption("fade");
	await expect(page.locator(".clip-inspector")).toContainText("转场");

	// 字幕轨道。
	await page.getByLabel("字幕文本").fill("第一行字幕");
	await page.getByRole("button", { name: "+ 字幕" }).click();
	await expect(page.locator(".timeline-row", { hasText: "字幕" })).toHaveCount(
		1,
	);
	await expect(page.locator(".timeline-clip.text")).toContainText("第一行字幕");

	await expect(page.locator(".editor-project")).toContainText("revision 1");

	await page.reload();
	await expect(page.locator(".editor-project")).toContainText("revision 1");
	await expect(page.locator(".timeline-row")).toHaveCount(2);
	await expect(page.locator(".timeline-clip.text")).toContainText("第一行字幕");
});

test("add an overlay track with transform and persist it", async ({ page }) => {
	await page.goto("/ui/");
	const name = `TL-OVERLAY-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await page.getByLabel("导入素材").setInputFiles({
		name: "overlay.png",
		mimeType: "image/png",
		buffer: png,
	});
	await page.getByRole("button", { name: "加入时间轴" }).click();
	await expect(page.locator(".timeline-clip")).toHaveCount(1);

	await page.getByRole("button", { name: "+ 视频轨" }).click();
	await page.getByLabel("落位轨道").selectOption("v2");
	await page.getByRole("button", { name: "加入时间轴" }).click();
	await expect(page.locator(".timeline-clip")).toHaveCount(2);

	const overlayClip = page.locator(".timeline-clip").nth(1);
	await overlayClip.click();
	await page
		.locator(".clip-inspector")
		.getByLabel(/^缩放 /)
		.fill("0.6");
	await page
		.locator(".clip-inspector")
		.getByLabel(/^横向 /)
		.fill("0.4");
	await page
		.locator(".clip-inspector")
		.getByLabel(/^不透明度 /)
		.fill("0.5");

	// 同一叠加轨再加一段，应该顺延而不是和上一段重叠。
	await page.getByRole("button", { name: "加入时间轴" }).click();
	await expect(page.locator(".timeline-clip")).toHaveCount(3);

	await expect(page.locator(".editor-project")).toContainText("revision 1");

	await page.reload();
	await expect(page.locator(".editor-project")).toContainText("revision 1");
	await expect(page.locator(".timeline-clip")).toHaveCount(3);
	const persisted = page.locator(".timeline-clip").nth(1);
	await persisted.click();
	await expect(
		page.locator(".clip-inspector").getByLabel(/^缩放 /),
	).toHaveValue("0.6");
	await expect(
		page.locator(".clip-inspector").getByLabel(/^横向 /),
	).toHaveValue("0.4");
	await expect(
		page.locator(".clip-inspector").getByLabel(/^不透明度 /),
	).toHaveValue("0.5");
});

test("create a character card and compile it into a prompt", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	const name = `CHAR-${Date.now()}`;
	await createProject(page, name);

	const png = Buffer.from(
		"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
		"base64",
	);
	await page.getByLabel("导入素材").setInputFiles({
		name: "ref.png",
		mimeType: "image/png",
		buffer: png,
	});

	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-characters").click();
	await page.getByRole("button", { name: "工程", exact: true }).click();
	await page.getByTestId("character-new").click();
	await page.getByLabel("角色名").fill("林昭");
	await page.getByLabel("角色外貌").fill("28 岁女性，黑色风衣");
	await page.getByLabel("角色服装").fill("湿发贴脸");
	await page.getByLabel("一致性约束").fill("左眉有疤");
	await page.getByTestId("character-save-project").click();
	await expect(
		page.locator(".character-list").getByText("林昭", { exact: true }),
	).toBeVisible();

	const projects = (
		await (await request.get("/api/v1/projects?limit=100")).json()
	).data as Array<{ id: string; name: string }>;
	const projectId = projects.find((item) => item.name === name)?.id;
	expect(projectId).toBeTruthy();
	const characters = (
		await (
			await request.get(`/api/v1/projects/${projectId}/characters`)
		).json()
	).data as Array<{ id: string; name: string }>;
	const characterId = characters.find((item) => item.name === "林昭")?.id;
	expect(characterId).toBeTruthy();
	const compiled = await request.post("/api/v1/prompts/compile", {
		data: {
			provider: "generic",
			language: "zh",
			subject: "雨夜对峙",
			project_id: projectId,
			character_ids: [characterId],
		},
	});
	expect(compiled.ok()).toBe(true);
	const positive = (await compiled.json()).data.positive as string;
	expect(positive).toContain("林昭");
	expect(positive).toContain("黑色风衣");
	expect(positive).toContain("湿发贴脸");
	expect(positive).toContain("左眉有疤");
});

test("style card applies prompt and negative", async ({ page, request }) => {
	await page.goto("/ui/");
	const name = `STYLE-PROMPT-${Date.now()}`;
	await createProject(page, name);
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-styles").click();
	await page.getByRole("button", { name: "全局", exact: true }).click();
	await page.getByRole("button", { name: "全部展开", exact: true }).click();
	await page.getByRole("button", { name: "国风影视", exact: true }).click();
	await expect(page.locator(".style-frame")).toBeVisible();
	await expect
		.poll(() =>
			page
				.locator(".style-frame")
				.evaluate((image: HTMLImageElement) => image.naturalWidth),
		)
		.toBeGreaterThan(0);
	const projects = (
		await (await request.get("/api/v1/projects?limit=100")).json()
	).data as Array<{ id: string; name: string }>;
	const projectId = projects.find((item) => item.name === name)?.id;
	expect(projectId).toBeTruthy();
	const compiled = await request.post("/api/v1/prompts/compile", {
		data: {
			provider: "generic",
			language: "zh",
			subject: "雨夜对峙",
			project_id: projectId,
			style_id: "ink-cinema",
		},
	});
	expect(compiled.ok()).toBe(true);
	const data = (await compiled.json()).data;
	expect(data.positive).toContain("国风电影感画面");
	expect(data.negative).toContain("高饱和");
});

test("compile prompt preview", async ({ page, request }) => {
	await page.goto("/ui/");
	await createProject(page, `PROMPT-PREVIEW-${Date.now()}`);
	const compiled = await request.post("/api/v1/prompts/compile", {
		data: {
			provider: "generic",
			language: "zh",
			subject: "雨夜女剑客",
			action: "拔剑转身",
		},
	});
	expect(compiled.ok()).toBe(true);
	const data = (await compiled.json()).data;
	expect(data.positive).toContain("【镜头】 雨夜女剑客；拔剑转身");
	expect(data.positive).toContain("【参数】 高细节");
	expect(data.negative).toContain("低质量");
	expect(data.negative).toContain("水印");
});

test("create, save and run a workflow", async ({ page }) => {
	await page.goto("/ui/");
	const project = `WF-${Date.now()}`;
	await createProject(page, project);

	await openProjectWorkflow(page, `WF-E2E-${Date.now()}`);
	await expect(page.getByText("revision 1", { exact: true })).toBeVisible();
	await expect(page.getByText("1 个节点")).toBeVisible();

	// 用节点表单加一个依赖节点，不手写 JSON。
	await page.getByRole("button", { name: /添加节点/ }).click();
	await page.getByLabel("节点 2 提示词").fill("续写 {{n1.text}}");
	await page.getByLabel("节点 2 依赖 n1").check();
	await page.getByTestId("workflow-save-project").click();
	await expect(page.getByText("revision 2", { exact: true })).toBeVisible();

	// 输入用键值表单；E2E 服务没有 models/text，运行应明确失败。
	await page.getByLabel("输入键").fill("topic");
	await page.getByLabel("输入值").fill("猫");
	await page.getByRole("button", { name: "添加输入" }).click();
	await page.getByRole("button", { name: "运行工作流" }).click();
	await expect(page.getByText("已排队运行")).toBeVisible();
	await expect(
		page.locator(".diagnostics-list").getByText("failed"),
	).toBeVisible();
	await expect(page.getByText(/未配置 models\/text/)).toBeVisible();
	await expect(page.getByRole("button", { name: "重试" })).toBeVisible();
});

test("workflow node drag persists its position", async ({ page, request }) => {
	await page.goto("/ui/");
	const project = `WFPOS-${Date.now()}`;
	await createProject(page, project);

	await openProjectWorkflow(page, "拖拽布局流程");
	await expect(page.getByText("1 个节点")).toBeVisible();

	const node = page.getByTestId("workflow-node-n1");
	await expect(node).toBeVisible();
	const beforeX = Number(await node.getAttribute("data-x"));
	await node.scrollIntoViewIfNeeded();
	const box = await node.boundingBox();
	expect(box).not.toBeNull();
	if (!box) return;
	await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
	await page.mouse.down();
	await page.mouse.move(
		box.x + box.width / 2 + 90,
		box.y + box.height / 2 + 40,
		{ steps: 6 },
	);
	await page.mouse.up();
	await expect
		.poll(async () => Number(await node.getAttribute("data-x")))
		.toBeGreaterThan(beforeX);

	await page.getByTestId("workflow-save-project").click();
	await expect(page.getByText("revision 2", { exact: true })).toBeVisible();

	const projects = (
		await (await request.get("/api/v1/projects?limit=100")).json()
	).data as Array<{ id: string; name: string }>;
	const projectId = must(projects.find((item) => item.name === project)).id;
	const workflows = (
		await (await request.get(`/api/v1/projects/${projectId}/workflows`)).json()
	).data as Array<{
		id: string;
		name: string;
		doc: { nodes: Array<{ position?: { x: number; y: number } }> };
	}>;
	const saved = must(workflows.find((item) => item.name === "拖拽布局流程"));
	expect(saved.doc.nodes[0]?.position?.x).toBeGreaterThan(beforeX);
});

test("workflow node parameter details are editable and persisted", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	const project = `WFPARAM-${Date.now()}`;
	await createProject(page, project);

	await openProjectWorkflow(page, "参数明细流程");
	await expect(page.getByText("1 个节点")).toBeVisible();

	await page.getByRole("button", { name: /添加节点/ }).click();
	await page.getByRole("button", { name: /添加节点/ }).click();
	await page.getByLabel("节点 2 提示词").fill("讨论 {{input.topic}}");
	await page.getByLabel("节点 3 提示词").fill("画 {{style}}");

	const node1 = page.locator(".workflow-node").nth(0);
	await expect(node1.locator(".workflow-node-details")).toContainText(
		"options",
	);
	await expect(node1.locator(".workflow-node-details")).toContainText("matrix");
	await expect(node1.locator(".workflow-node-details")).toContainText("loop");
	await expect(node1.locator(".workflow-node-details")).toContainText(
		"discussion",
	);
	await expect(node1.locator(".workflow-node-details")).toContainText(
		"position",
	);
	await node1.getByLabel("节点 1 标签").fill("关键帧");
	await node1.getByLabel("节点 1 执行条件").fill("{{input.topic}} contains 猫");
	await node1.getByLabel("节点 1 options").fill('{"width":1024,"height":576}');
	await node1.getByLabel("节点 1 matrix").fill('{"style":["水彩","油画"]}');
	await node1.getByTestId("workflow-node-apply").click();
	await expect(node1.locator(".workflow-node-details")).toContainText("关键帧");
	await expect(node1.locator(".workflow-node-details")).toContainText("水彩");

	const node2 = page.locator(".workflow-node").nth(1);
	await node2.getByLabel("节点 2 讨论参与者").fill("编剧, 摄影");
	await node2.getByLabel("节点 2 讨论轮数").fill("3");
	await node2.getByTestId("workflow-node-apply").click();

	const node3 = page.locator(".workflow-node").nth(2);
	await node3.getByLabel("节点 3 循环变量").fill("style");
	await node3.getByLabel("节点 3 循环取值").fill("水彩, 版画");
	await node3.getByTestId("workflow-node-apply").click();

	await page.getByTestId("workflow-save-project").click();
	await expect(page.getByText("revision 2", { exact: true })).toBeVisible();

	const projects = (
		await (await request.get("/api/v1/projects?limit=100")).json()
	).data as Array<{ id: string; name: string }>;
	const projectId = must(projects.find((item) => item.name === project)).id;
	const workflows = (
		await (await request.get(`/api/v1/projects/${projectId}/workflows`)).json()
	).data as Array<{
		id: string;
		name: string;
		doc: {
			nodes: Array<Record<string, unknown>>;
		};
	}>;
	const saved = must(workflows.find((item) => item.name === "参数明细流程"));
	expect(saved.doc.nodes[0]?.label).toBe("关键帧");
	expect(saved.doc.nodes[0]?.when).toBe("{{input.topic}} contains 猫");
	expect(saved.doc.nodes[0]?.options).toEqual({ width: 1024, height: 576 });
	expect(saved.doc.nodes[0]?.matrix).toEqual({ style: ["水彩", "油画"] });
	expect(saved.doc.nodes[1]?.discussion).toEqual({
		participants: ["编剧", "摄影"],
		rounds: 3,
		synthesis: true,
	});
	expect(saved.doc.nodes[2]?.loop).toEqual({
		var: "style",
		items: ["水彩", "版画"],
	});
});

test("export a workflow and import it back as a bundle", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	const project = `WFIO-${Date.now()}`;
	await createProject(page, project);

	await openProjectWorkflow(page, "导出源流程");
	await expect(page.getByText("1 个节点")).toBeVisible();

	const projects = (
		await (await request.get("/api/v1/projects?limit=100")).json()
	).data as Array<{ id: string; name: string }>;
	const projectId = must(projects.find((item) => item.name === project)).id;
	const workflows = (
		await (await request.get(`/api/v1/projects/${projectId}/workflows`)).json()
	).data as Array<{ id: string; name: string }>;
	const source = must(workflows.find((item) => item.name === "导出源流程"));
	const exported = await request.get(`/api/v1/workflows/${source.id}/export`);
	expect(exported.headers()["content-disposition"]).toContain(".sdwflow.json");
	const bundle = JSON.parse(await exported.text());
	bundle.name = "导入的流程";

	const file = {
		name: "workflow.sdwflow.json",
		mimeType: "application/json",
		buffer: Buffer.from(JSON.stringify(bundle)),
	};
	await page.getByLabel("导入工作流").setInputFiles(file);
	await expect(page.getByText("导入 1 个，跳过 0 个")).toBeVisible();
	const imported = page.locator(".diagnostics-list li").filter({
		has: page.getByRole("button", { name: "导入的流程" }),
	});
	await expect(imported).toContainText("1 个节点");
	await expect(page.getByRole("link", { name: "导出" })).toBeVisible();

	// 再导一次同一个包 → 同名跳过。
	await page.getByLabel("导入工作流").setInputFiles(file);
	await expect(page.getByText(/导入 0 个，跳过 1 个/)).toBeVisible();
	await expect(page.getByText(/已存在同名工作流/)).toBeVisible();
});

test("agent approval settings and system panels", async ({ page, request }) => {
	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-agent").click();
	await expect(page.getByRole("heading", { name: "Agent 审批" })).toBeVisible();
	await expect(page.getByTestId("agent-approval-none")).toBeChecked();

	const approval = async () =>
		(await (await request.get("/api/v1/config/agent/approval/resolve")).json())
			.data.value as {
			all: boolean;
			tools: string[];
		};

	await page.getByTestId("agent-approval-all").click();
	await page.getByRole("button", { name: "保存审批设置" }).click();
	await expect.poll(async () => (await approval()).all).toBe(true);

	await page.getByTestId("agent-approval-tools").click();
	await expect(page.locator(".approval-tools li").first()).toBeVisible();
	const toolName = (
		(await page.locator(".approval-tools li b").first().textContent()) ?? ""
	).trim();
	await page.getByLabel(`审批工具 ${toolName}`).check();
	await page.getByRole("button", { name: "保存审批设置" }).click();
	await expect.poll(async () => (await approval()).tools).toContain(toolName);

	// 恢复默认不拦截，避免影响其它用例。
	await page.getByTestId("agent-approval-none").click();
	await page.getByRole("button", { name: "保存审批设置" }).click();
	await expect.poll(async () => (await approval()).all).toBe(false);

	// 系统分类拆分后，更新/账单/诊断各自独立。
	await page.getByTestId("config-cat-update").click();
	// 显式把 SDW_UPDATE_URL 设为空（E2E 服务启动时）时，更新面板要明确提示关闭。
	await expect(
		page.getByText(
			"更新源已关闭（SDW_UPDATE_URL 为空）；未设置时默认用内置更新源。",
		),
	).toBeVisible();
	await expect(page.getByRole("button", { name: "检查更新" })).toBeVisible();

	await page.getByTestId("config-cat-cost").click();
	// 费用对账：没有付费调用时明确提示，不显示假数据。
	await expect(page.getByText("费用用量与对账")).toBeVisible();
	await expect(page.getByText("这段时间还没有付费调用。")).toBeVisible();

	// 账单对账：导入一张账单，能看到与程序用量的差额，再删除。
	await expect(page.getByText("供应商账单对账")).toBeVisible();
	await expect(
		page.getByText("还没有账单；导入后这里会显示与程序用量的差额。"),
	).toBeVisible();
	await page.getByLabel("供应商").fill("deepseek");
	await page.getByLabel("模型（可空）").fill("deepseek-chat");
	await page.getByLabel("金额").fill("12.5");
	await page.getByLabel("周期开始").fill("2026-12-01");
	await page.getByLabel("周期结束").fill("2026-12-07");
	await page.getByRole("button", { name: "导入账单" }).click();
	await expect(page.getByText("已导入账单")).toBeVisible();
	await expect(
		page.locator(".billing-panel").getByText("deepseek", { exact: true }),
	).toBeVisible();
	await expect(page.getByText(/差额 12\.50/).first()).toBeVisible();
	await page.getByRole("button", { name: "删除账单" }).click();
	await expect(page.getByText("已删除账单")).toBeVisible();
	await expect(
		page.getByText("还没有账单；导入后这里会显示与程序用量的差额。"),
	).toBeVisible();

	await page.getByTestId("config-cat-diagnostics").click();
	// 诊断面板：数据目录、检查项、复制按钮、日志上传入口。
	await expect(
		page.getByRole("button", { name: "复制诊断信息" }),
	).toBeVisible();
	await expect(page.getByText("database", { exact: true })).toBeVisible();
	await expect(page.getByText("data_dir", { exact: true })).toBeVisible();
	await expect(page.getByText("log_upload", { exact: true })).toBeVisible();
	// E2E 服务没有日志上传配置：诊断页可以直接填写地址/Token，并明确显示未配置。
	const logSettings = page.locator(".log-upload-settings");
	await expect(logSettings).toContainText("未配置");
	await expect(logSettings.getByTestId("log-upload-url")).toBeEditable();
	await expect(logSettings.getByTestId("log-upload-token")).toBeEditable();
	const logUpload = page.locator(".log-upload");
	await expect(logUpload).toContainText("未配置");
	await expect(logUpload).toBeVisible();
	await expect(
		page.locator(".diagnostics-panel").locator(":scope > *").last(),
	).toHaveAttribute("data-testid", "diagnostics-logs-card");
});

test("show provider status without leaking keys", async ({ page }) => {
	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-providers").click();
	await page.getByText("模型供应商（只读）").click();
	const row = page
		.locator(".diagnostics-list li")
		.filter({ hasText: "SDW_TEXT_KEY" });
	await expect(row).toContainText("openai_compatible");
	await expect(row).toContainText("本地");
	await expect(row).toContainText("未设置");
	await expect(page.getByText(/本地 7 · 云端 0/)).toBeVisible();

	await page.getByTestId("config-cat-models").click();
	// 本地模型按功能分组，每个模型都有真实下载按钮。
	await expect(page.locator(".local-models .section-title")).toContainText(
		"本地模型",
	);
	await expect(page.getByTestId("local-model-group-video")).toBeVisible();
	await expect(page.getByTestId("local-model-group-image")).toBeVisible();
	await expect(page.getByTestId("model-download-h3-fl2va-int8")).toBeVisible();
	await expect(page.getByTestId("model-download-sd35-medium")).toBeVisible();
});

test("archive and restore a project", async ({ page }) => {
	await page.goto("/ui/");
	const name = `ARCHIVE-${Date.now()}`;
	await createProject(page, name);

	await page.getByTestId("tab-files").click();
	await page.getByRole("button", { name: "归档" }).click();
	await expect(page.getByText("已归档")).toBeVisible();

	await page.getByRole("button", { name: "取消归档" }).click();
	await expect(page.getByText("进行中")).toBeVisible();
});
