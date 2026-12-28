import { expect, test } from "@playwright/test";
import { must } from "../src/shared/must";
import { createProject } from "./helpers";

const PNG = Buffer.from(
	"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
	"base64",
);

async function newProject(page: import("@playwright/test").Page, name: string) {
	await createProject(page, name);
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
	await page.mouse.move(must(box).x + 3, must(box).y + 200);
	await page.mouse.down();
	await page.mouse.move(must(box).x + 63, must(box).y + 200, { steps: 6 });
	await page.mouse.up();
	const after = await width();
	expect(after).toBeGreaterThan(before);

	// 双击回到默认宽度。
	await splitter.dblclick();
	expect(await width()).toBe(252);

	// 再拖一次，刷新后仍然是拖动后的宽度。
	const box2 = await splitter.boundingBox();
	await page.mouse.move(must(box2).x + 3, must(box2).y + 200);
	await page.mouse.down();
	await page.mouse.move(must(box2).x + 43, must(box2).y + 200, { steps: 4 });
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
	await createProject(page, `REVDETAIL-${Date.now()}`, {
		manualImportAutoApprove: false,
	});
	await page.getByLabel("导入素材").setInputFiles([
		{ name: "keep.png", mimeType: "image/png", buffer: PNG },
		{
			name: "drop.txt",
			mimeType: "text/plain",
			buffer: Buffer.from("第二段字幕"),
		},
	]);

	await expect(page.locator(".review-card")).toHaveCount(2);
	const card = page.locator(".review-card").first();
	expect(await card.evaluate((node) => getComputedStyle(node).display)).toBe(
		"grid",
	);
	const shotBox = await card.locator(".review-shot").boundingBox();
	const infoBox = await card.locator(".review-card-info").boundingBox();
	const cardBox = await card.boundingBox();
	expect(cardBox).not.toBeNull();
	expect(shotBox).not.toBeNull();
	expect(infoBox).not.toBeNull();
	expect(must(cardBox).height).toBeLessThan(220);
	expect(must(infoBox).x).toBeGreaterThan(must(shotBox).x + 80);
	await expect(card.locator(".label-form")).toHaveCount(0);
	await expect(card.locator(".chip-x")).toHaveCount(0);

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
	await expect(detail.locator(".label-form")).toHaveCount(0);
	await expect(detail.locator(".chip-x")).toHaveCount(0);

	// 详情里通过 → 状态立即更新，通过按钮消失但仍可打回。
	await detail.getByRole("button", { name: "通过", exact: true }).click();
	await expect(detail.locator(".state")).toHaveText("approved");
	await expect(
		detail.getByRole("button", { name: "通过", exact: true }),
	).toHaveCount(0);
	await expect(
		detail.getByRole("button", { name: "打回", exact: true }),
	).toBeVisible();

	// Esc 关闭。
	await page.keyboard.press("Escape");
	await expect(page.locator(".review-detail")).toHaveCount(0);

	// 打回直接生效；已打回的素材才出现「彻底删除」，且要二次确认。
	await page.getByTestId("review-filter-pending").click();
	await expect(page.locator(".review-card")).toHaveCount(1);
	const peak = page.locator(".review-card").first();
	const filename = (await peak.locator(".asset-path").textContent()) ?? "";
	await peak.getByRole("button", { name: "详情" }).click();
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
	const projectId = must(projects.find((item) => item.name === project)).id;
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
	await expect(
		page.locator('.jobs-desk input[data-field-path="topic"]'),
	).toHaveValue("猫");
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

	await expect(page.getByTestId("close-behavior-tray")).toBeChecked();
	await page.getByTestId("close-behavior-exit").click();
	await expect(page.getByTestId("close-behavior-exit")).toBeChecked();

	const resolved = async () =>
		(await (await request.get("/api/v1/config/desktop/default/resolve")).json())
			.data.value.close_behavior as string;
	await expect.poll(resolved).toBe("exit");

	// 改回默认，避免影响同一轮 E2E 的其它用例。
	await page.getByTestId("close-behavior-tray").click();
	await expect.poll(resolved).toBe("tray");
});

test("Agent settings persist Enter / Ctrl+Enter send mode", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-agent").click();

	const resolved = async () =>
		(await (await request.get("/api/v1/config/desktop/default/resolve")).json())
			.data.value.agent_send_mode as string;

	await expect(page.getByTestId("agent-send-mode-ctrl-enter")).toBeChecked();
	await page.getByTestId("agent-send-mode-enter").click();
	await expect(page.getByTestId("agent-send-mode-enter")).toBeChecked();
	await expect.poll(resolved).toBe("enter");

	await page.getByTestId("agent-send-mode-ctrl-enter").click();
	await expect(page.getByTestId("agent-send-mode-ctrl-enter")).toBeChecked();
	await expect.poll(resolved).toBe("ctrl_enter");
});

test("model settings page removes auto-configured role cards", async ({
	page,
}) => {
	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-models").click();
	await expect(
		page.getByRole("heading", { name: "模型", exact: true }),
	).toBeVisible();
	await expect(page.locator(".model-card")).toHaveCount(0);
	await expect(page.getByText("剧本、提示词、分镜描述")).toHaveCount(0);
	await expect(page.getByText("镜头视频（默认走 ComfyUI）")).toHaveCount(0);
	await expect(page.getByTestId("provider-card-bailian")).toHaveCount(0);

	await page.getByTestId("config-cat-providers").click();
	await expect(
		page.getByRole("heading", { name: "供应商", exact: true }),
	).toBeVisible();
	await expect(page.getByTestId("provider-card-bailian")).toBeVisible();
});

test("import and clear a ComfyUI workflow without editing JSON", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-models").click();

	const panel = page.locator(".comfy-workflow-panel");
	await expect(panel).toContainText("未配置");
	await panel.getByLabel("导入 ComfyUI 工作流").setInputFiles({
		name: "comfy.json",
		mimeType: "application/json",
		buffer: Buffer.from(JSON.stringify({ 1: { class_type: "KSampler" } })),
	});
	await expect(panel).toContainText("已配置");

	await expect
		.poll(async () => {
			const status = (
				await (await request.get("/api/v1/providers/status")).json()
			).data.providers as Array<{ role: string; workflow_ready?: boolean }>;
			return status.find((item) => item.role === "video")?.workflow_ready;
		})
		.toBe(true);

	await panel.getByRole("button", { name: "清除" }).click();
	await expect(panel).toContainText("未配置");
	await request.delete("/api/v1/config/models/video?scope=global");
});

test("global resources are inherited by projects and built-ins save as editable copies", async ({
	page,
}) => {
	await page.goto("/ui/");
	await newProject(page, `LIB-${Date.now()}`);
	await page.getByTestId("tab-config").click();

	// 工作流：工程自动继承全局；内置项可编辑并另存到项目，不再有复制按钮。
	await page.getByTestId("config-cat-workflows").click();
	await page.getByRole("button", { name: "全局", exact: true }).click();
	await expect(
		page.getByRole("button", { name: "短剧三镜头起步" }),
	).toBeVisible();
	await page.getByRole("button", { name: "短剧三镜头起步" }).click();
	await expect(page.locator(".workflow-node-details").first()).toContainText(
		"options",
	);
	await expect(page.locator(".workflow-node-details").first()).toContainText(
		"matrix",
	);
	await expect(page.getByRole("button", { name: "复制到工程" })).toHaveCount(0);
	await expect(page.getByTestId("workflow-save-global")).toBeVisible();
	const workflowCopy = `工程工作流-${Date.now()}`;
	await page.getByLabel("工作流名称").fill(workflowCopy);
	await page.getByTestId("workflow-save-project").click();
	await expect(page.getByTestId("workflow-editor-message")).toBeVisible();
	await page.getByTestId("workflow-close-editor").click();
	await expect(page.getByRole("button", { name: workflowCopy })).toBeVisible();
	await page.getByRole("button", { name: "全局", exact: true }).click();
	await expect(
		page.getByRole("button", { name: "短剧三镜头起步" }),
	).toBeVisible();
	await expect(page.getByRole("button", { name: workflowCopy })).toHaveCount(0);

	// 风格卡：工程自动包含全局；编辑内置卡并保存到项目会生成自定义副本。
	await page.getByTestId("config-cat-styles").click();
	await page.getByRole("button", { name: "全局", exact: true }).click();
	await page.getByRole("button", { name: "全部展开", exact: true }).click();
	expect(
		await page.locator(".style-library-card").count(),
	).toBeGreaterThanOrEqual(90);
	await expect(page.locator(".style-library-card svg")).toHaveCount(0);
	const styleCardCount = await page.locator(".style-library-card").count();
	await expect(page.locator(".style-library-card img")).toHaveCount(styleCardCount);
	await expect
		.poll(() =>
			page
				.locator(".style-library-card img")
				.evaluateAll((images: HTMLImageElement[]) =>
					images.every((image) => image.complete && image.naturalWidth > 0),
				),
		)
		.toBe(true);
	await page.getByRole("button", { name: /极简扁平/ }).click();
	const styleDialog = page.locator(".style-edit-modal");
	await expect(styleDialog).toBeVisible();
	await expect(page.locator(".styles-panel > section.panel")).toHaveCount(1);
	await expect(styleDialog.getByTestId("builtin-copy-badge")).toBeVisible();
	await expect(page.getByRole("button", { name: "复制到工程" })).toHaveCount(0);
	const imageOrder = styleDialog.getByTestId("style-image-model-order");
	const videoOrder = styleDialog.getByTestId("style-video-model-order");
	await expect(
		imageOrder.locator(".model-order-list li").first(),
	).toContainText("doubao-seedream-5-0-flash-260915");
	await expect(
		videoOrder.locator(".model-order-list li").first(),
	).toContainText("doubao-seedance-2-0-fast-260128");
	await imageOrder
		.locator(".model-order-list li")
		.nth(1)
		.getByRole("button", { name: /^上移/ })
		.click();
	await expect(
		imageOrder.locator(".model-order-list li").first(),
	).toContainText("doubao-seedream-5-5-261028");
	await videoOrder
		.locator(".model-order-list li")
		.nth(1)
		.getByRole("button", { name: /^上移/ })
		.click();
	await expect(
		videoOrder.locator(".model-order-list li").first(),
	).toContainText("MiniMax-Hailuo-2.3-Fast");
	const styleCopy = `工程风格-${Date.now()}`;
	await page.getByLabel("名称", { exact: true }).fill(styleCopy);
	await styleDialog.getByTestId("style-save-project").click();
	await expect(page.getByTestId("style-message")).toBeVisible();
	await expect(styleDialog).toHaveCount(0);
	await expect(
		page.getByRole("button", { name: styleCopy, exact: true }),
	).toBeVisible();
	await page.getByRole("button", { name: styleCopy, exact: true }).click();
	const savedStyleDialog = page.locator(".style-edit-modal");
	await expect(
		savedStyleDialog
			.getByTestId("style-image-model-order")
			.locator(".model-order-list li")
			.first(),
	).toContainText("doubao-seedream-5-5-261028");
	await expect(
		savedStyleDialog
			.getByTestId("style-video-model-order")
			.locator(".model-order-list li")
			.first(),
	).toContainText("MiniMax-Hailuo-2.3-Fast");
	await savedStyleDialog.getByTestId("style-close-editor").click();
	await expect(
		page.getByRole("button", { name: /极简扁平/ }),
	).toBeVisible();
	await page.getByRole("button", { name: "全局", exact: true }).click();
	await expect(
		page.getByRole("button", { name: styleCopy, exact: true }),
	).toHaveCount(0);

	// 特效模板：同样继承全局并支持另存到项目。
	await page.getByTestId("config-cat-effects").click();
	await page.getByRole("button", { name: "全局", exact: true }).click();
	await page.getByRole("button", { name: "干净淡入淡出", exact: true }).click();
	await expect(page.getByRole("button", { name: "复制到工程" })).toHaveCount(0);
	const effectCopy = `工程特效-${Date.now()}`;
	await page.getByLabel("名称", { exact: true }).fill(effectCopy);
	await page.getByTestId("effect-save-project").click();
	await expect(page.getByTestId("effect-message")).toBeVisible();
	await expect(
		page.getByRole("button", { name: effectCopy, exact: true }),
	).toBeVisible();

	// 角色卡：内置角色可编辑另存，且不再提供复制按钮。
	await page.getByTestId("config-cat-characters").click();
	await page.getByRole("button", { name: "全局", exact: true }).click();
	await expect(page.locator('img[alt*="角色缩略图"]')).toHaveCount(3);
	await expect
		.poll(() =>
			page
				.locator('img[alt*="角色缩略图"]')
				.first()
				.evaluate((image: HTMLImageElement) => image.naturalWidth),
		)
		.toBeGreaterThan(0);
	const builtinCharacter = page
		.locator(".character-list li")
		.filter({ hasText: "通用女主·林昭" });
	await builtinCharacter.getByRole("button", { name: "编辑" }).click();
	await expect(page.getByRole("button", { name: "复制到工程" })).toHaveCount(0);
	const characterCopy = `工程角色-${Date.now()}`;
	await page.getByLabel("角色名").fill(characterCopy);
	await page.getByTestId("character-save-project").click();
	await expect(page.getByTestId("character-message")).toBeVisible();
	await expect(
		page.locator(".character-list").getByText(characterCopy),
	).toBeVisible();
});
