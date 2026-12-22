# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/workspace-customization.spec.ts >> agent ui guide highlights targets, waits for clicks and can exit
- Location: ui/tests/workspace-customization.spec.ts:117:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  20  | 		.getByPlaceholder("失忆侦探在雨夜追查自己的过去")
  21  | 		.fill("失忆侦探在雨夜追查自己的过去");
  22  | 	await page
  23  | 		.getByPlaceholder("例如：冷蓝霓虹、湿润反光、电影级浅景深、低饱和青橙对比")
  24  | 		.fill("冷蓝霓虹，湿润反光");
  25  | 	await page.getByRole("button", { name: "创建工程" }).click();
  26  | 	await expect(page.getByTestId("project-select")).not.toHaveValue("");
  27  | 
  28  | 	await expect
  29  | 		.poll(async () => {
  30  | 			const list = (
  31  | 				await (await request.get("/api/v1/projects?limit=100")).json()
  32  | 			).data as Array<{
  33  | 				name: string;
  34  | 				creative: { genre?: string; visual_style?: string };
  35  | 			}>;
  36  | 			const found = list.find((item) => item.name === projectName);
  37  | 			return found ? `${found.creative.genre}|${found.creative.visual_style}` : "";
  38  | 		})
  39  | 		.toBe("赛博悬疑|冷蓝霓虹，湿润反光");
  40  | 
  41  | 	// 主工作区的组件设置入口不能挡住编辑器自己的按钮。
  42  | 	await page.getByTestId("editor-generate").click();
  43  | 	await expect(page.getByRole("dialog", { name: "生成" })).toBeVisible();
  44  | 	await page.locator(".generate-modal .modal-head button").click();
  45  | 
  46  | 	await page.getByTestId("tab-config").click();
  47  | 	await page.getByTestId("config-cat-creative").click();
  48  | 	await expect(page.locator(".creative-panel")).toContainText("项目创作设定");
  49  | 	await page.getByTestId("edit-project-creative").click();
  50  | 	await expect(page.getByText("完整创作与辅助配置")).toBeVisible();
  51  | 	await expect(page.getByText("光线氛围", { exact: true })).toBeVisible();
  52  | 	await expect(
  53  | 		page.getByPlaceholder("赛博悬疑 / 古风甜宠 / 都市奇幻"),
  54  | 	).toHaveValue("赛博悬疑");
  55  | 	await page
  56  | 		.getByPlaceholder("赛博悬疑 / 古风甜宠 / 都市奇幻")
  57  | 		.fill("科幻悬疑");
  58  | 	await page.getByTestId("save-project-creative").click();
  59  | 	await expect(
  60  | 		page.getByText("项目设定已保存，后续生成会自动引用"),
  61  | 	).toBeVisible();
  62  | 
  63  | 	await page.getByTestId("config-cat-prompts").click();
  64  | 	await expect(
  65  | 		page.getByRole("heading", { name: "提示词编译" }),
  66  | 	).toBeVisible();
  67  | 	await page.getByTestId("open-prompt-editor").click();
  68  | 	await page.getByRole("button", { name: "编译提示词" }).click();
  69  | 	const positive = page.locator(".prompt-positive");
  70  | 	await expect(positive).toContainText("科幻悬疑");
  71  | 	await expect(positive).toContainText("失忆侦探在雨夜追查自己的过去");
  72  | 	await expect(positive).toContainText("冷蓝霓虹");
  73  | 
  74  | 	await page.route("**/api/v1/prompts/refine", async (route) => {
  75  | 		await route.fulfill({
  76  | 			status: 200,
  77  | 			contentType: "application/json",
  78  | 			body: JSON.stringify({
  79  | 				data: {
  80  | 					plan: {
  81  | 						provider: "generic",
  82  | 						positive: "基础提示词",
  83  | 						negative: "低清晰度",
  84  | 						sections: [],
  85  | 						truncated: false,
  86  | 					},
  87  | 					prompt: "最终导演级提示词：雨夜霓虹中的失忆侦探，湿润反光与浅景深。",
  88  | 					rounds: [
  89  | 						{
  90  | 							round: 1,
  91  | 							focus: "主体动作、环境和光线",
  92  | 							output: "补充雨滴、霓虹反射与人物微表情",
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
> 120 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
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
```