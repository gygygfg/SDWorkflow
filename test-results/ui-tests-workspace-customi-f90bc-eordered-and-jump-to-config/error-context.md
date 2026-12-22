# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/workspace-customization.spec.ts >> components can be customized, hidden, reordered and jump to config
- Location: ui/tests/workspace-customization.spec.ts:190:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  93  | 						},
  94  | 						{
  95  | 							round: 2,
  96  | 							focus: "镜头连续性与导演审校",
  97  | 							output: "统一冷蓝青橙对比并锁定镜头运动",
  98  | 						},
  99  | 					],
  100 | 					model: "mock-director",
  101 | 					prompt_tokens: 120,
  102 | 					completion_tokens: 80,
  103 | 				},
  104 | 			}),
  105 | 		});
  106 | 	});
  107 | 	await page.getByTestId("prompt-refine").click();
  108 | 	const refined = page.locator(".prompt-refine-result");
  109 | 	await expect(refined).toContainText("AI 循环细化结果");
  110 | 	await expect(refined).toContainText("mock-director");
  111 | 	await expect(page.locator(".prompt-refined")).toContainText(
  112 | 		"最终导演级提示词",
  113 | 	);
  114 | 	await expect(refined).toContainText("补充雨滴、霓虹反射与人物微表情");
  115 | });
  116 | 
  117 | test("agent ui guide highlights targets, waits for clicks and can exit", async ({
  118 | 	page,
  119 | }) => {
  120 | 	await page.goto("/ui/");
  121 | 
  122 | 	await page.evaluate(() => {
  123 | 		window.dispatchEvent(
  124 | 			new CustomEvent("sdw:ui-guide", {
  125 | 				detail: {
  126 | 					id: "guide-e2e",
  127 | 					title: "新建工程引导",
  128 | 					intro: "跟着提示完成两步操作",
  129 | 					steps: [
  130 | 						{
  131 | 							index: 0,
  132 | 							selector: "tab-files",
  133 | 							instruction: "先打开文件页",
  134 | 							wait_for: "click",
  135 | 							placement: "bottom",
  136 | 							timeout_ms: 0,
  137 | 						},
  138 | 						{
  139 | 							index: 1,
  140 | 							selector: "tab-config",
  141 | 							instruction: "再进入配置页",
  142 | 							wait_for: "manual",
  143 | 							placement: "bottom",
  144 | 							timeout_ms: 0,
  145 | 						},
  146 | 					],
  147 | 				},
  148 | 			}),
  149 | 		);
  150 | 	});
  151 | 
  152 | 	await expect(page.getByTestId("ui-guide-overlay")).toBeVisible();
  153 | 	await expect(page.getByTestId("ui-guide-highlight")).toBeVisible();
  154 | 	const popover = page.getByTestId("ui-guide-popover");
  155 | 	const overlay = page.getByTestId("ui-guide-overlay");
  156 | 	await expect(popover).toContainText("先打开文件页");
  157 | 	await expect(overlay).toContainText("步骤 1/2");
  158 | 
  159 | 	await page.locator('[data-guide-id="tab-files"]').click();
  160 | 	await expect(popover).toContainText("再进入配置页");
  161 | 	await expect(overlay).toContainText("步骤 2/2");
  162 | 	await expect(page.locator(".files-desk")).toBeVisible();
  163 | 
  164 | 	await popover.getByRole("button", { name: "完成引导" }).click();
  165 | 	await expect(page.getByTestId("ui-guide-overlay")).toHaveCount(0);
  166 | 
  167 | 	await page.evaluate(() => {
  168 | 		window.dispatchEvent(
  169 | 			new CustomEvent("sdw:ui-guide", {
  170 | 				detail: {
  171 | 					id: "guide-exit",
  172 | 					title: "退出测试",
  173 | 					steps: [
  174 | 						{
  175 | 							index: 0,
  176 | 							selector: "tab-jobs",
  177 | 							instruction: "这里可以退出",
  178 | 							wait_for: "manual",
  179 | 						},
  180 | 					],
  181 | 				},
  182 | 			}),
  183 | 		);
  184 | 	});
  185 | 	await expect(page.getByTestId("ui-guide-overlay")).toBeVisible();
  186 | 	await page.getByTestId("ui-guide-exit").click();
  187 | 	await expect(page.getByTestId("ui-guide-overlay")).toHaveCount(0);
  188 | });
  189 | 
  190 | test("components can be customized, hidden, reordered and jump to config", async ({
  191 | 	page,
  192 | }) => {
> 193 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  194 | 	await createProject(page, `CUSTOM-${Date.now()}`);
  195 | 	await page.getByTestId("tab-files").click();
  196 | 
  197 | 	const overview = page.locator('[data-component-id="files-overview"]');
  198 | 	await expect(overview).toBeVisible();
  199 | 
  200 | 	await page.getByTestId("component-config-files-overview").click();
  201 | 	await expect(page.getByTestId("config-cat-creative")).toHaveClass(/on/);
  202 | 	await expect(page.locator(".creative-panel")).toContainText("项目创作设定");
  203 | 
  204 | 	await page.getByTestId("tab-files").click();
  205 | 	await page.getByTestId("component-customize-files-overview").click();
  206 | 	const settings = page.getByTestId("component-settings-files-overview");
  207 | 	await expect(settings).toBeVisible();
  208 | 	await settings.getByLabel("工程概览自定义标题").fill("我的项目概览");
  209 | 	await settings.getByLabel("紧凑工程概览").check();
  210 | 	await settings.getByRole("button", { name: "完成" }).click();
  211 | 	await expect(overview).toHaveClass(/component-compact/);
  212 | 	await expect(overview).toHaveAttribute("data-custom-title", "我的项目概览");
  213 | 
  214 | 	await page.reload();
  215 | 	await page.getByTestId("tab-files").click();
  216 | 	await expect(
  217 | 		page.locator('[data-component-id="files-overview"]'),
  218 | 	).toHaveAttribute("data-custom-title", "我的项目概览");
  219 | 
  220 | 	await page.getByTestId("open-layout").click();
  221 | 	const manager = page.getByTestId("layout-manager");
  222 | 	await expect(manager).toBeVisible();
  223 | 	await page.getByTestId("layout-visible-files-overview").uncheck();
  224 | 	await expect(page.locator('[data-component-id="files-overview"]')).toHaveCount(0);
  225 | 	await page.getByTestId("layout-visible-files-overview").check();
  226 | 	await expect(page.locator('[data-component-id="files-overview"]')).toHaveCount(1);
  227 | 
  228 | 	await manager.getByRole("button", { name: "上移 最近素材" }).click();
  229 | 	await page.getByTestId("layout-close").click();
  230 | 	const overviewBox = await page
  231 | 		.locator('[data-component-id="files-overview"]')
  232 | 		.boundingBox();
  233 | 	const recentBox = await page
  234 | 		.locator('[data-component-id="files-recent"]')
  235 | 		.boundingBox();
  236 | 	expect(must(overviewBox).y).toBeGreaterThan(must(recentBox).y);
  237 | 
  238 | 	await page.getByTestId("open-layout").click();
  239 | 	await page.getByTestId("layout-reset").click();
  240 | 	await page.getByTestId("layout-close").click();
  241 | 	await expect(
  242 | 		page.locator('[data-component-id="files-overview"]'),
  243 | 	).not.toHaveAttribute("data-custom-title", "我的项目概览");
  244 | 	const resetBox = await page
  245 | 		.locator('[data-component-id="files-overview"]')
  246 | 		.boundingBox();
  247 | 	const resetRecentBox = await page
  248 | 		.locator('[data-component-id="files-recent"]')
  249 | 		.boundingBox();
  250 | 	expect(must(resetBox).y).toBeLessThan(must(resetRecentBox).y);
  251 | });
  252 | 
  253 | test("splitter drag respects automatic main-content boundary", async ({
  254 | 	page,
  255 | }) => {
  256 | 	await page.goto("/ui/");
  257 | 	const layout = page.locator(".layout");
  258 | 	const splitter = page.getByTestId("splitter-left");
  259 | 	const content = page.locator(".editor-content");
  260 | 	const width = async () =>
  261 | 		Number(
  262 | 			await layout.evaluate((element) =>
  263 | 				getComputedStyle(element)
  264 | 					.getPropertyValue("--sidebar-w")
  265 | 					.replace("px", "")
  266 | 					.trim(),
  267 | 			),
  268 | 		);
  269 | 
  270 | 	const layoutBox = must(await layout.boundingBox());
  271 | 	const splitterBox = must(await splitter.boundingBox());
  272 | 	await page.mouse.move(splitterBox.x + 3, splitterBox.y + 200);
  273 | 	await page.mouse.down();
  274 | 	await page.mouse.move(layoutBox.x + layoutBox.width - 20, splitterBox.y + 200, {
  275 | 		steps: 8,
  276 | 	});
  277 | 	await page.mouse.up();
  278 | 
  279 | 	expect(await width()).toBeLessThan(560);
  280 | 	const contentBox = must(await content.boundingBox());
  281 | 	expect(contentBox.width).toBeGreaterThan(360);
  282 | 
  283 | 	await splitter.dblclick();
  284 | 	expect(await width()).toBe(252);
  285 | });
  286 | 
  287 | test("config layout controls component size, alignment and panel widths", async ({
  288 | 	page,
  289 | }) => {
  290 | 	await page.goto("/ui/");
  291 | 	await createProject(page, `LAYOUT-CONFIG-${Date.now()}`);
  292 | 	await page.getByTestId("tab-config").click();
  293 | 	await page.getByTestId("config-cat-layout").click();
```