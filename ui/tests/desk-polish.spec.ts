import { expect, test } from "@playwright/test";

const PNG = Buffer.from(
	"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
	"base64",
);

async function newProject(page: import("@playwright/test").Page, name: string) {
	await page.getByTestId("tab-files").click();
	await page.getByLabel("新工程").fill(name);
	await page.getByRole("button", { name: "创建工程" }).click();
	await expect(page.getByTestId("project-select")).not.toHaveValue("");
}

test("desk splitters resize, reset and persist across reloads", async ({
	page,
}) => {
	await page.goto("/ui/");
	const layout = page.locator(".layout");
	const splitter = page.getByTestId("splitter-left");
	await expect(splitter).toBeVisible();

	const width = async () =>
		Number(
			await layout.evaluate((el) =>
				getComputedStyle(el)
					.getPropertyValue("--sidebar-w")
					.replace("px", "")
					.trim(),
			),
		);

	expect(await width()).toBeGreaterThan(0);
	const before = await width();
	const box = await splitter.boundingBox();
	expect(box).not.toBeNull();
	await page.mouse.move(box!.x + 3, box!.y + 200);
	await page.mouse.down();
	await page.mouse.move(box!.x + 63, box!.y + 200, { steps: 6 });
	await page.mouse.up();
	const after = await width();
	expect(after).toBeGreaterThan(before);

	// 双击回到默认宽度。
	await splitter.dblclick();
	expect(await width()).toBe(252);

	// 再拖一次，刷新后仍然是拖动后的宽度。
	const box2 = await splitter.boundingBox();
	await page.mouse.move(box2!.x + 3, box2!.y + 200);
	await page.mouse.down();
	await page.mouse.move(box2!.x + 43, box2!.y + 200, { steps: 4 });
	await page.mouse.up();
	const persisted = await width();
	expect(persisted).toBeGreaterThan(252);

	await page.reload();
	expect(await width()).toBe(persisted);
});

test("narrow layout uses sidebar and agent drawers", async ({ page }) => {
	await page.setViewportSize({ width: 720, height: 800 });
	await page.goto("/ui/");

	const sidebar = page.locator(".sidebar").first();
	await expect(page.getByTestId("sidebar-toggle")).toBeVisible();
	await expect(page.getByTestId("splitter-left")).toBeHidden();

	await page.getByTestId("sidebar-toggle").click();
	await expect(page.getByTestId("drawer-backdrop")).toBeVisible();
	await expect(sidebar).toBeInViewport();

	await page
		.getByTestId("drawer-backdrop")
		.click({ position: { x: 620, y: 400 } });
	await expect(page.getByTestId("drawer-backdrop")).toHaveCount(0);

	await page.getByTestId("agent-toggle").click();
	await expect(page.locator(".agent-dock")).toBeInViewport();
	await page.keyboard.press("Escape");
	await expect(page.getByTestId("drawer-backdrop")).toHaveCount(0);
});

test("review card opens a detail drawer with history and safe purge", async ({
	page,
}) => {
	await page.goto("/ui/");
	await newProject(page, `REVDETAIL-${Date.now()}`);
	await page.getByLabel("导入素材").setInputFiles([
		{ name: "keep.png", mimeType: "image/png", buffer: PNG },
		{
			name: "drop.txt",
			mimeType: "text/plain",
			buffer: Buffer.from("第二段字幕"),
		},
	]);
	await expect(page.locator(".asset-list li")).toHaveCount(2);

	await page.getByTestId("tab-review").click();
	await expect(page.locator(".review-card")).toHaveCount(2);

	// 在「全部」里通过，素材不会从当前列表消失，方便确认状态立即回写。
	await page.getByTestId("review-filter-all").click();
	await page
		.locator(".review-card")
		.first()
		.getByRole("button", { name: "详情" })
		.click();
	const detail = page.locator(".review-detail");
	await expect(detail).toBeVisible();
	await expect(detail).toContainText("image");

	// 详情里通过 → 状态立即更新。
	await detail.getByRole("button", { name: "通过", exact: true }).click();
	await expect(detail.locator(".state")).toHaveText("approved");

	// Esc 关闭。
	await page.keyboard.press("Escape");
	await expect(page.locator(".review-detail")).toHaveCount(0);

	// 打回需要原因；已打回的素材才出现「彻底删除」，且要二次确认。
	await page.getByTestId("review-filter-pending").click();
	await expect(page.locator(".review-card")).toHaveCount(1);
	const peak = page.locator(".review-card").first();
	const filename = await peak.locator(".asset-path").innerText();
	await peak.getByRole("button", { name: "详情" }).click();
	page.once("dialog", (dialog) => dialog.accept("构图不对"));
	await page
		.locator(".review-detail")
		.getByRole("button", { name: "打回", exact: true })
		.click();
	await expect(page.locator(".review-detail")).toHaveCount(0);

	await page.getByTestId("review-filter-rejected").click();
	await expect(page.locator(".review-card")).toHaveCount(1);
	await page
		.locator(".review-card")
		.first()
		.getByRole("button", { name: "详情" })
		.click();
	await expect(page.locator(".review-detail")).toContainText(filename);

	const purge = page.locator(".review-purge button");
	await purge.click();
	await expect(purge).toHaveText("确认彻底删除");
	await purge.click();
	await expect(page.locator(".review-detail")).toHaveCount(0);
	await expect(page.locator(".review-card")).toHaveCount(0);
});

test("job desk lists workflow runs with input and state", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	const project = `RUNS-${Date.now()}`;
	await newProject(page, project);

	const projects = (
		await (await request.get("/api/v1/projects?limit=100")).json()
	).data as Array<{
		id: string;
		name: string;
	}>;
	const projectId = projects.find((item) => item.name === project)!.id;
	const created = await request.post(
		`/api/v1/projects/${projectId}/workflows`,
		{
			data: {
				name: "任务页流程",
				doc: {
					nodes: [{ id: "n1", kind: "text", prompt: "写 {{input.topic}}" }],
				},
			},
		},
	);
	expect(created.ok()).toBeTruthy();
	const workflow = (await created.json()).data as { id: string };
	const run = await request.post(`/api/v1/workflows/${workflow.id}/runs`, {
		data: { input: { topic: "猫" } },
	});
	expect(run.ok()).toBeTruthy();

	await page.getByTestId("tab-jobs").click();
	await page.getByTestId("jobs-tab-runs").click();
	await expect(page.getByLabel("工作流")).toHaveValue(workflow.id);
	await expect(page.locator(".job-run-list .job-row")).toHaveCount(1);
	await expect(page.locator(".job-run-list .job-row")).toContainText(
		/queued|running|succeeded|failed/,
	);

	await page.locator(".job-run-list .job-row").first().click();
	await expect(page.locator(".jobs-desk .desk-head h2")).toHaveText(
		"任务页流程",
	);
	await expect(page.locator(".jobs-desk")).toContainText('"topic": "猫"');
});

test("files desk recent asset opens the editor with that asset selected", async ({
	page,
}) => {
	await page.goto("/ui/");
	await newProject(page, `RECENT-${Date.now()}`);
	await page.getByLabel("导入素材").setInputFiles({
		name: "picked.png",
		mimeType: "image/png",
		buffer: PNG,
	});
	await expect(page.locator(".asset-list li")).toHaveCount(1);

	await page.getByTestId("tab-files").click();
	await expect(page.locator(".recent-asset")).toHaveCount(1);
	await page.locator(".recent-asset").click();

	await expect(page.locator(".asset-sidebar")).toBeVisible();
	await expect(page.locator(".asset-list .asset.on")).toHaveCount(1);
	await expect(page.getByRole("button", { name: "P 图" })).toBeVisible();
	await expect(page.locator(".pe")).toHaveCount(0);
});

test("desktop settings persist tray / exit close behavior", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-desktop").click();

	await expect(page.getByTestId("close-behavior-tray")).toHaveAttribute(
		"aria-checked",
		"true",
	);
	await page.getByTestId("close-behavior-exit").click();
	await expect(page.getByTestId("close-behavior-exit")).toHaveAttribute(
		"aria-checked",
		"true",
	);

	const resolved = async () =>
		(await (await request.get("/api/v1/config/desktop/default/resolve")).json())
			.data.value.close_behavior as string;
	await expect.poll(resolved).toBe("exit");

	// 改回默认，避免影响同一轮 E2E 的其它用例。
	await page.getByTestId("close-behavior-tray").click();
	await expect.poll(resolved).toBe("tray");
});

test("model settings cards are read-only and toggle without raw JSON", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-models").click();
	await expect(
		page.getByRole("heading", { name: "模型与供应商" }),
	).toBeVisible();

	const card = page
		.locator(".model-card")
		.filter({ hasText: "剧本、提示词、分镜描述" })
		.first();
	await expect(card.locator(".model-card-readonly")).toContainText(
		"http://127.0.0.1:8080/v1",
	);
	await expect(card.locator(".model-card-readonly")).toContainText(
		"local-text",
	);
	await expect(card.getByLabel("文本 服务地址")).toHaveCount(0);
	await expect(card.getByLabel("文本 模型名")).toHaveCount(0);
	await expect(card.getByRole("button", { name: "保存" })).toHaveCount(0);

	const resolve = async () =>
		(await (await request.get("/api/v1/config/models/text/resolve")).json())
			.data.value as {
			enabled: boolean;
			model: string;
		};

	// 开关直接落库，不需要再点保存。
	await card.getByLabel("启用 文本").check();
	await expect(card.locator(".model-switch")).toContainText("已启用");
	await expect.poll(async () => (await resolve()).enabled).toBe(true);
	await expect.poll(async () => (await resolve()).model).toBe("local-text");

	await card.getByLabel("启用 文本").uncheck();
	await expect.poll(async () => (await resolve()).enabled).toBe(false);

	// 清理：删掉覆盖值，回到默认禁用配置。
	await request.delete("/api/v1/config/models/text?scope=global");
	await expect(page).toHaveURL(/\/ui\//);
});

test("import and clear a ComfyUI workflow without editing JSON", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-models").click();

	const card = page
		.locator(".model-card")
		.filter({ hasText: "镜头视频" })
		.first();
	await card.getByLabel("导入 ComfyUI 工作流").setInputFiles({
		name: "comfy.json",
		mimeType: "application/json",
		buffer: Buffer.from(JSON.stringify({ 1: { class_type: "KSampler" } })),
	});
	await expect(card).toContainText("已配置");

	await expect
		.poll(async () => {
			const status = (
				await (await request.get("/api/v1/providers/status")).json()
			).data.providers as Array<{ role: string; workflow_ready?: boolean }>;
			return status.find((item) => item.role === "video")?.workflow_ready;
		})
		.toBe(true);

	await card.getByRole("button", { name: "清除" }).click();
	await expect(card).toContainText("未配置");
	await request.delete("/api/v1/config/models/video?scope=global");
});
