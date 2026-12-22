# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/workspace-customization.spec.ts >> project creative scaffold feeds prompts and shows AI refine rounds
- Location: ui/tests/workspace-customization.spec.ts:6:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  1   | import { expect, test } from "@playwright/test";
  2   | 
  3   | import { must } from "../src/shared/must";
  4   | import { createProject } from "./helpers";
  5   | 
  6   | test("project creative scaffold feeds prompts and shows AI refine rounds", async ({
  7   | 	page,
  8   | 	request,
  9   | }) => {
> 10  | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  11  | 	const projectName = `CREATIVE-${Date.now()}`;
  12  | 
  13  | 	await page.getByTestId("tab-files").click();
  14  | 	await page.getByLabel("新工程").fill(projectName);
  15  | 	await page.getByText("创作设定（画风 / 人物 / 场景，可选）").click();
  16  | 	await page
  17  | 		.getByPlaceholder("赛博悬疑 / 古风甜宠 / 都市奇幻")
  18  | 		.fill("赛博悬疑");
  19  | 	await page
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
```