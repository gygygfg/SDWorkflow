# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/workspace-customization.spec.ts >> splitter drag respects automatic main-content boundary
- Location: ui/tests/workspace-customization.spec.ts:253:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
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
  193 | 	await page.goto("/ui/");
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
> 256 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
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
  294 | 	await expect(page.getByRole("heading", { name: "布局" })).toBeVisible();
  295 | 
  296 | 	const row = page.getByTestId("config-layout-row-files-overview");
  297 | 	await row.getByLabel("工程概览宽度百分比").fill("72");
  298 | 	await row.getByLabel("工程概览最小高度").fill("320");
  299 | 	await row.getByLabel("工程概览水平位置").selectOption("center");
  300 | 
  301 | 	await page.getByLabel("配置 Agent 宽度").fill("380");
  302 | 	await expect
  303 | 		.poll(() =>
  304 | 			page.locator(".layout").evaluate((element) =>
  305 | 				getComputedStyle(element).getPropertyValue("--agent-w").trim(),
  306 | 			),
  307 | 		)
  308 | 		.toBe("380px");
  309 | 	await page.getByLabel("配置界面密度").selectOption("compact");
  310 | 	await expect(page.locator(".app")).toHaveClass(/density-compact/);
  311 | 
  312 | 	await page.getByTestId("tab-files").click();
  313 | 	const overview = page.locator('[data-component-id="files-overview"]');
  314 | 	await expect(overview).toBeVisible();
  315 | 	const style = await overview.evaluate((element) => {
  316 | 		const computed = getComputedStyle(element);
  317 | 		return {
  318 | 			width: element.style.width,
  319 | 			minHeight: computed.minHeight,
  320 | 			alignSelf: computed.alignSelf,
  321 | 			justifySelf: computed.justifySelf,
  322 | 		};
  323 | 	});
  324 | 	expect(style.width).toBe("72%");
  325 | 	expect(style.minHeight).toBe("320px");
  326 | 	expect(style.alignSelf).toBe("center");
  327 | 	expect(style.justifySelf).toBe("center");
  328 | });
  329 | 
```