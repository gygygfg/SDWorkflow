# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/branches.spec.ts >> branches copy the timeline and keep revisions isolated
- Location: ui/tests/branches.spec.ts:10:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  1  | import { expect, test } from "@playwright/test";
  2  | import { must } from "../src/shared/must";
  3  | import { addAssetToTimeline, createProject } from "./helpers";
  4  | 
  5  | const PNG = Buffer.from(
  6  | 	"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  7  | 	"base64",
  8  | );
  9  | 
  10 | test("branches copy the timeline and keep revisions isolated", async ({
  11 | 	page,
  12 | 	request,
  13 | }) => {
> 14 | 	await page.goto("/ui/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  15 | 	const name = `BRANCH-${Date.now()}`;
  16 | 	await createProject(page, name);
  17 | 
  18 | 	// 新工程默认有 main 分支，并且是 current。
  19 | 	await expect(page.getByLabel("当前分支")).toContainText("当前 main");
  20 | 	await expect(page.getByLabel("选择分支")).toHaveValue(/.+/);
  21 | 
  22 | 	await addAssetToTimeline(page, "branch.png", PNG, 1);
  23 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  24 | 
  25 | 	// 新建 alt：默认复制当前分支时间轴，但不自动切 current。
  26 | 	await page.getByLabel("新分支名").fill("alt");
  27 | 	await page.getByRole("button", { name: "新建分支" }).click();
  28 | 	await expect(page.getByLabel("选择分支").locator("option")).toHaveCount(2);
  29 | 	await expect(page.getByLabel("当前分支")).toContainText("当前 main");
  30 | 
  31 | 	// 切到 alt：看到复制过来的 1 个 clip，revision 独立从 1 开始。
  32 | 	await page.getByLabel("选择分支").selectOption("alt");
  33 | 	await expect(page.getByLabel("当前分支")).toContainText("当前 alt");
  34 | 	await expect(page.locator(".timeline-clip")).toHaveCount(1);
  35 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  36 | 
  37 | 	// 在 alt 上改时间轴并保存，revision 走到 2。
  38 | 	await page.getByRole("button", { name: "加入时间轴" }).click();
  39 | 	await expect(page.locator(".timeline-clip")).toHaveCount(2);
  40 | 	await expect(page.locator(".editor-project")).toContainText("revision 2");
  41 | 
  42 | 	// 切回 main：内容还是 1 个 clip、revision 1，不受 alt 影响。
  43 | 	await page.getByLabel("选择分支").selectOption("main");
  44 | 	await expect(page.getByLabel("当前分支")).toContainText("当前 main");
  45 | 	await expect(page.locator(".timeline-clip")).toHaveCount(1);
  46 | 	await expect(page.locator(".editor-project")).toContainText("revision 1");
  47 | 
  48 | 	// 再切回 alt：自己的 2 个 clip 和 revision 2 都还在。
  49 | 	await page.getByLabel("选择分支").selectOption("alt");
  50 | 	await expect(page.getByLabel("当前分支")).toContainText("当前 alt");
  51 | 	await expect(page.locator(".timeline-clip")).toHaveCount(2);
  52 | 	await expect(page.locator(".editor-project")).toContainText("revision 2");
  53 | 
  54 | 	// 同名分支在界面上报 409。
  55 | 	await page.getByLabel("新分支名").fill("alt");
  56 | 	await page.getByRole("button", { name: "新建分支" }).click();
  57 | 	await expect(page.getByText(/分支 alt 已存在/)).toBeVisible();
  58 | 
  59 | 	// 回到 main，服务端分支列表与 current 一致。
  60 | 	await page.getByLabel("选择分支").selectOption("main");
  61 | 	await expect(page.getByLabel("当前分支")).toContainText("当前 main");
  62 | 
  63 | 	const projects = (
  64 | 		await (await request.get("/api/v1/projects?limit=100")).json()
  65 | 	).data as Array<{ id: string; name: string }>;
  66 | 	const project = projects.find((item) => item.name === name);
  67 | 	expect(project).toBeTruthy();
  68 | 	const branches = (
  69 | 		await (
  70 | 			await request.get(`/api/v1/projects/${must(project).id}/branches`)
  71 | 		).json()
  72 | 	).data as Array<{ name: string; is_current: boolean }>;
  73 | 	expect(branches.map((branch) => branch.name).sort()).toEqual(["alt", "main"]);
  74 | 	expect(branches.find((branch) => branch.is_current)?.name).toBe("main");
  75 | });
  76 | 
```