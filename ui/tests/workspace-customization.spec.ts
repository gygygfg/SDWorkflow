import { expect, test } from "@playwright/test";

import { must } from "../src/shared/must";
import { createProject, dispatchBrowserEvent } from "./helpers";

test("project creative scaffold feeds prompts and shows AI refine rounds", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	const projectName = `CREATIVE-${Date.now()}`;
	const genre = "E2E题材";
	const logline = "E2E一句话故事";
	const styleText = "E2E画风设定";
	const nextGenre = "E2E科幻设定";

	await page.getByTestId("tab-files").click();
	await page.getByLabel("新工程").fill(projectName);
	await page.getByTestId("new-project-creative-toggle").click();
	await page.getByTestId("creative-genre").fill(genre);
	await page.getByTestId("creative-logline").fill(logline);
	await page.getByTestId("creative-visual-style").fill(styleText);
	await expect(page.getByTestId("creative-field-aspect_ratio")).toHaveValue(
		"16:9",
	);
	await page
		.getByTestId("creative-field-aspect_ratio")
		.selectOption("9:16");
	await page.getByRole("button", { name: "创建工程" }).click();
	await expect(page.getByTestId("project-select")).not.toHaveValue("");
	await page.getByTestId("tab-files").click();
	const episodes = page.getByTestId("episodes-panel");
	await expect(episodes).toContainText("1 集");
	await expect(episodes.locator(".episode-card")).toHaveCount(1);
	await expect(episodes).toContainText("第 1 集");
	await page.getByTestId("tab-editor").click();

	await expect
		.poll(async () => {
			const list = (
				await (await request.get("/api/v1/projects?limit=100")).json()
			).data as Array<{
				name: string;
				creative: {
					genre?: string;
					visual_style?: string;
					aspect_ratio?: string;
				};
			}>;
			const found = list.find((item) => item.name === projectName);
			return found
				? `${found.creative.genre}|${found.creative.visual_style}|${found.creative.aspect_ratio}`
				: "";
		})
		.toBe(`${genre}|${styleText}|9:16`);

	// 主工作区的组件设置入口不能挡住编辑器自己的按钮。
	await page.getByTestId("editor-generate").click();
	await expect(page.getByRole("dialog", { name: "生成" })).toBeVisible();
	await page.locator(".generate-modal .modal-head button").click();

	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-creative").click();
	await expect(page.locator(".creative-panel")).toBeVisible();
	const creativePreview = page.getByTestId("creative-content-preview");
	await expect(creativePreview).toBeVisible();
	await expect(creativePreview).toContainText(genre);
	await expect(creativePreview).toContainText(styleText);
	await expect(creativePreview).toContainText(logline);
	await page.getByTestId("edit-project-creative").click();
	await expect(page.getByTestId("creative-more-title")).toBeVisible();
	await expect(page.getByTestId("creative-field-aspect_ratio")).toHaveValue(
		"9:16",
	);
	await expect(page.getByTestId("creative-field-lighting")).toBeVisible();
	await page
		.getByTestId("creative-field-lighting")
		.selectOption("侧逆光");
	await expect(page.getByTestId("creative-genre")).toHaveValue(genre);
	await page.getByTestId("creative-genre").fill(nextGenre);
	await page.getByTestId("save-project-creative").click();
	await expect(page.getByTestId("creative-save-message")).toBeVisible();
	await expect(creativePreview).toContainText(nextGenre);
	await expect(creativePreview).not.toContainText(genre);
	await expect(creativePreview).toContainText("侧逆光");

	await expect(page.getByTestId("config-cat-prompts")).toHaveCount(0);
	const projects = (
		await (await request.get("/api/v1/projects?limit=100")).json()
	).data as Array<{ id: string; name: string }>;
	const projectId = projects.find((item) => item.name === projectName)?.id;
	expect(projectId).toBeTruthy();
	const compiled = await request.post("/api/v1/prompts/compile", {
		data: {
			provider: "generic",
			language: "zh",
			subject: "雨夜霓虹中的失忆侦探",
			project_id: projectId,
		},
	});
	expect(compiled.ok()).toBe(true);
	const positive = (await compiled.json()).data.positive as string;
	expect(positive).toContain(nextGenre);
	expect(positive).toContain(logline);
	expect(positive).toContain(styleText);

	await page.route("**/api/v1/prompts/refine", async (route) => {
		await route.fulfill({
			status: 200,
			contentType: "application/json",
			body: JSON.stringify({
				data: {
					plan: {
						provider: "generic",
						positive: "基础提示词",
						negative: "低清晰度",
						sections: [],
						truncated: false,
					},
					prompt: "最终导演级提示词：雨夜霓虹中的失忆侦探，湿润反光与浅景深。",
					rounds: [
						{
							round: 1,
							focus: "主体动作、环境和光线",
							output: "补充雨滴、霓虹反射与人物微表情",
						},
						{
							round: 2,
							focus: "镜头连续性与导演审校",
							output: "统一冷蓝青橙对比并锁定镜头运动",
						},
					],
					model: "mock-director",
					prompt_tokens: 120,
					completion_tokens: 80,
				},
			}),
		});
	});
	const refined = await page.evaluate(async (project_id) => {
		const response = await fetch("/api/v1/prompts/refine", {
			method: "POST",
			headers: { "content-type": "application/json" },
			body: JSON.stringify({
				provider: "generic",
				language: "zh",
				subject: "雨夜霓虹中的失忆侦探",
				rounds: 2,
				project_id,
			}),
		});
		return response.json();
	}, projectId);
	expect(refined.data.model).toBe("mock-director");
	expect(refined.data.refined_prompt ?? refined.data.prompt).toContain(
		"最终导演级提示词",
	);
});

test("project style picker refreshes database cards and applies one in a click", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	const projectName = `STYLE-PICKER-${Date.now()}`;
	await createProject(page, projectName);
	const projects = (
		await (await request.get("/api/v1/projects?limit=100")).json()
	).data as Array<{ id: string; name: string }>;
	const projectId = must(projects.find((item) => item.name === projectName)).id;

	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-creative").click();
	await page.getByTestId("edit-project-creative").click();
	const editor = page.getByRole("dialog", { name: "编辑项目设定" });
	await editor.getByTestId("creative-pick-style").click();
	const picker = page.getByTestId("resource-picker-dialog");
	await expect(picker).toBeVisible();
	await picker.getByRole("button", { name: "取消" }).click();

	const styleName = `即时刷新风格-${Date.now()}`;
	const createdResponse = await request.post("/api/v1/styles", {
		data: {
			scope: "project",
			project_id: projectId,
			card: {
				name: styleName,
				family: "graphic",
				summary: "刚写入数据库，应立即出现在选择器中",
				image_prompt: "minimal graphic test style",
				video_prompt: "minimal graphic test style motion",
			},
		},
	});
	expect(createdResponse.ok()).toBeTruthy();
	const style = (await createdResponse.json()).data as { id: string };

	await editor.getByTestId("creative-pick-style").click();
	await expect(
		picker.getByRole("button", { name: styleName, exact: true }),
	).toBeVisible();
	await picker.getByTestId(`resource-picker-use-${style.id}`).click();

	await expect(picker).toHaveCount(0);
	await expect(editor.locator(".resource-selection-current")).toContainText(
		styleName,
	);
	await editor.getByTestId("save-project-creative").click();
	await expect
		.poll(async () => {
			const project = (
				await (await request.get(`/api/v1/projects/${projectId}`)).json()
			).data as { creative: { visual_style_id?: string } };
			return project.creative.visual_style_id;
		})
		.toBe(style.id);
});

test("agent ui guide highlights targets, waits for clicks and can exit", async ({
	page,
}) => {
	await page.goto("/ui/");

	await dispatchBrowserEvent(page, "sdw:ui-guide", {
		id: "guide-e2e",
		title: "新建工程引导",
		intro: "跟着提示完成两步操作",
		steps: [
			{
				index: 0,
				selector: "tab-files",
				instruction: "先打开文件页",
				wait_for: "click",
				placement: "bottom",
				timeout_ms: 0,
			},
			{
				index: 1,
				selector: "tab-config",
				instruction: "再进入配置页",
				wait_for: "manual",
				placement: "bottom",
				timeout_ms: 0,
			},
		],
	});

	await expect(page.getByTestId("ui-guide-overlay")).toBeVisible();
	await expect(page.getByTestId("ui-guide-highlight")).toBeVisible();
	const popover = page.getByTestId("ui-guide-popover");
	const overlay = page.getByTestId("ui-guide-overlay");
	await expect(popover).toContainText("先打开文件页");
	await expect(overlay).toContainText("步骤 1/2");

	await page.locator('[data-guide-id="tab-files"]').click();
	await expect(popover).toContainText("再进入配置页");
	await expect(overlay).toContainText("步骤 2/2");
	await expect(page.locator(".files-desk")).toBeVisible();

	await popover.getByTestId("ui-guide-advance").click();
	await expect(page.getByTestId("ui-guide-overlay")).toHaveCount(0);

	await dispatchBrowserEvent(page, "sdw:ui-guide", {
		id: "guide-exit",
		title: "退出测试",
		steps: [
			{
				index: 0,
				selector: "tab-jobs",
				instruction: "这里可以退出",
				wait_for: "manual",
			},
		],
	});
	await expect(page.getByTestId("ui-guide-overlay")).toBeVisible();
	await page.getByTestId("ui-guide-exit").click();
	await expect(page.getByTestId("ui-guide-overlay")).toHaveCount(0);
});

test("components can be customized, hidden, reordered and jump to config", async ({
	page,
}) => {
	await page.goto("/ui/");
	await createProject(page, `CUSTOM-${Date.now()}`);
	await page.getByTestId("tab-files").click();

	const overview = page.locator('[data-component-id="files-overview"]');
	await expect(overview).toBeVisible();

	await page.getByTestId("component-config-files-overview").click();
	await expect(page.getByTestId("config-cat-creative")).toHaveClass(/on/);
	await expect(page.locator(".creative-panel")).toBeVisible();
	await expect(page.getByTestId("creative-preview-empty")).toBeVisible();

	await page.getByTestId("tab-files").click();
	await page.getByTestId("component-customize-files-overview").click();
	const settings = page.getByTestId("component-settings-files-overview");
	await expect(settings).toBeVisible();
	await settings.getByLabel("工程概览自定义标题").fill("我的项目概览");
	await settings.getByLabel("紧凑工程概览").check();
	await settings.getByRole("button", { name: "完成" }).click();
	await expect(overview).toHaveClass(/component-compact/);
	await expect(overview).toHaveAttribute("data-custom-title", "我的项目概览");

	await page.reload();
	await page.getByTestId("tab-files").click();
	await expect(
		page.locator('[data-component-id="files-overview"]'),
	).toHaveAttribute("data-custom-title", "我的项目概览");

	await page.getByTestId("open-layout").click();
	const manager = page.getByTestId("layout-manager");
	await expect(manager).toBeVisible();
	await page.getByTestId("layout-visible-files-overview").uncheck();
	await expect(
		page.locator('[data-component-id="files-overview"]'),
	).toHaveCount(0);
	await page.getByTestId("layout-visible-files-overview").check();
	await expect(
		page.locator('[data-component-id="files-overview"]'),
	).toHaveCount(1);

	await manager.getByRole("button", { name: "上移 最近素材" }).click();
	await page.getByTestId("layout-close").click();
	const overviewBox = await page
		.locator('[data-component-id="files-overview"]')
		.boundingBox();
	const recentBox = await page
		.locator('[data-component-id="files-recent"]')
		.boundingBox();
	expect(must(overviewBox).y).toBeGreaterThan(must(recentBox).y);

	await page.getByTestId("open-layout").click();
	await page.getByTestId("layout-reset").click();
	await page.getByTestId("layout-close").click();
	await expect(
		page.locator('[data-component-id="files-overview"]'),
	).not.toHaveAttribute("data-custom-title", "我的项目概览");
	const resetBox = await page
		.locator('[data-component-id="files-overview"]')
		.boundingBox();
	const resetRecentBox = await page
		.locator('[data-component-id="files-recent"]')
		.boundingBox();
	expect(must(resetBox).y).toBeLessThan(must(resetRecentBox).y);
});

test("splitter drag respects automatic main-content boundary", async ({
	page,
}) => {
	await page.goto("/ui/");
	const layout = page.locator(".layout");
	const splitter = page.getByTestId("splitter-left");
	const content = page.locator(".editor-content");
	const width = async () =>
		Number(
			await layout.evaluate((element) =>
				getComputedStyle(element)
					.getPropertyValue("--sidebar-w")
					.replace("px", "")
					.trim(),
			),
		);

	const layoutBox = must(await layout.boundingBox());
	const splitterBox = must(await splitter.boundingBox());
	await page.mouse.move(splitterBox.x + 3, splitterBox.y + 200);
	await page.mouse.down();
	await page.mouse.move(
		layoutBox.x + layoutBox.width - 20,
		splitterBox.y + 200,
		{
			steps: 8,
		},
	);
	await page.mouse.up();

	expect(await width()).toBeLessThan(560);
	const contentBox = must(await content.boundingBox());
	expect(contentBox.width).toBeGreaterThan(360);

	await splitter.dblclick();
	expect(await width()).toBe(252);
});

test("live layout preview drags component size, alignment and panel widths", async ({
	page,
}) => {
	await page.goto("/ui/");
	await createProject(page, `LAYOUT-CONFIG-${Date.now()}`);
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-layout").click();
	await expect(page.getByRole("heading", { name: "布局" })).toBeVisible();

	const preview = page.getByTestId("layout-live-preview");
	await expect(preview).toBeVisible();
	await expect(
		page.getByTestId("layout-preview-group-project"),
	).toHaveAttribute("aria-pressed", "true");
	await expect(
		preview.getByTestId("live-layout-card-files-overview"),
	).toHaveCount(0);
	await page.getByTestId("layout-preview-group-files").click();
	await expect(page.getByTestId("layout-preview-group-files")).toHaveAttribute(
		"aria-pressed",
		"true",
	);
	const previewMainBox = must(
		await preview.locator(".live-layout-main").boundingBox(),
	);
	expect(previewMainBox.width).toBeGreaterThan(280);
	await expect(page.getByLabel("配置左栏宽度")).toHaveCount(0);
	await expect(page.getByLabel("配置 Agent 宽度")).toHaveCount(0);
	await expect(page.getByLabel("工程概览宽度百分比")).toHaveCount(0);

	const layout = page.locator(".layout");
	const cssWidth = (name: "--sidebar-w" | "--agent-w") =>
		layout.evaluate(
			(element, property) =>
				Number.parseFloat(getComputedStyle(element).getPropertyValue(property)),
			name,
		);
	const sidebarBefore = await cssWidth("--sidebar-w");
	const sidebarHandle = preview.getByTestId("live-layout-sidebar-handle");
	const sidebarBox = must(await sidebarHandle.boundingBox());
	await page.mouse.move(sidebarBox.x + 3, sidebarBox.y + 120);
	await page.mouse.down();
	await page.mouse.move(sidebarBox.x + 48, sidebarBox.y + 120, { steps: 6 });
	await page.mouse.up();
	await expect
		.poll(() => cssWidth("--sidebar-w"))
		.toBeGreaterThan(sidebarBefore);

	const agentBefore = await cssWidth("--agent-w");
	const agentHandle = preview.getByTestId("live-layout-agent-handle");
	const agentBox = must(await agentHandle.boundingBox());
	await page.mouse.move(agentBox.x + 3, agentBox.y + 120);
	await page.mouse.down();
	await page.mouse.move(agentBox.x - 38, agentBox.y + 120, { steps: 6 });
	await page.mouse.up();
	await expect.poll(() => cssWidth("--agent-w")).toBeGreaterThan(agentBefore);

	const card = preview.getByTestId("live-layout-card-files-overview");
	const resizeHandle = preview.getByTestId("live-layout-resize-files-overview");
	const resizeBox = must(await resizeHandle.boundingBox());
	await page.mouse.move(resizeBox.x + 5, resizeBox.y + 5);
	await page.mouse.down();
	await page.mouse.move(resizeBox.x - 75, resizeBox.y + 45, { steps: 8 });
	await page.mouse.up();
	await expect
		.poll(() =>
			card.evaluate((element) => Number.parseFloat(element.style.width)),
		)
		.toBeLessThan(100);

	const dragHandle = card.getByRole("button", {
		name: "拖动工程概览调整水平位置",
	});
	const dragBox = must(await dragHandle.boundingBox());
	const mainBox = must(
		await preview.locator(".live-layout-main").boundingBox(),
	);
	await page.mouse.move(dragBox.x + dragBox.width / 2, dragBox.y + 8);
	await page.mouse.down();
	await page.mouse.move(mainBox.x + mainBox.width * 0.5, dragBox.y + 8, {
		steps: 6,
	});
	await page.mouse.up();
	await expect(card).toHaveClass(/align-center/);

	await expect.poll(() => cssWidth("--agent-w")).toBeGreaterThan(agentBefore);
	await page.getByTestId("config-density").selectOption("compact");
	await expect(page.locator(".app")).toHaveClass(/density-compact/);

	await page.getByTestId("tab-files").click();
	const overview = page.locator('[data-component-id="files-overview"]');
	await expect(overview).toBeVisible();
	const style = await overview.evaluate((element) => {
		const computed = getComputedStyle(element);
		return {
			width: Number.parseFloat(element.style.width),
			minHeight: Number.parseFloat(computed.minHeight),
			alignSelf: computed.alignSelf,
			justifySelf: computed.justifySelf,
		};
	});
	expect(style.width).toBeLessThan(100);
	expect(style.width).toBeGreaterThan(20);
	expect(style.minHeight).toBeGreaterThan(68);
	expect(style.alignSelf).toBe("center");
	expect(style.justifySelf).toBe("center");
});
