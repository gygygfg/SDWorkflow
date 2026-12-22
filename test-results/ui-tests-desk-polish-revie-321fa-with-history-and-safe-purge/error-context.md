# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/desk-polish.spec.ts >> review card opens a detail drawer with history and safe purge
- Location: ui/tests/desk-polish.spec.ts:83:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  1   | import { expect, test } from "@playwright/test";
  2   | import { must } from "../src/shared/must";
  3   | import { createProject } from "./helpers";
  4   | 
  5   | const PNG = Buffer.from(
  6   | 	"iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=",
  7   | 	"base64",
  8   | );
  9   | 
  10  | async function newProject(page: import("@playwright/test").Page, name: string) {
  11  | 	await createProject(page, name);
  12  | }
  13  | 
  14  | test("desk splitters resize, reset and persist across reloads", async ({
  15  | 	page,
  16  | }) => {
  17  | 	await page.goto("/ui/");
  18  | 	const layout = page.locator(".layout");
  19  | 	const splitter = page.getByTestId("splitter-left");
  20  | 	await expect(splitter).toBeVisible();
  21  | 
  22  | 	const width = async () =>
  23  | 		Number(
  24  | 			await layout.evaluate((el) =>
  25  | 				getComputedStyle(el)
  26  | 					.getPropertyValue("--sidebar-w")
  27  | 					.replace("px", "")
  28  | 					.trim(),
  29  | 			),
  30  | 		);
  31  | 
  32  | 	expect(await width()).toBeGreaterThan(0);
  33  | 	const before = await width();
  34  | 	const box = await splitter.boundingBox();
  35  | 	expect(box).not.toBeNull();
  36  | 	await page.mouse.move(must(box).x + 3, must(box).y + 200);
  37  | 	await page.mouse.down();
  38  | 	await page.mouse.move(must(box).x + 63, must(box).y + 200, { steps: 6 });
  39  | 	await page.mouse.up();
  40  | 	const after = await width();
  41  | 	expect(after).toBeGreaterThan(before);
  42  | 
  43  | 	// 双击回到默认宽度。
  44  | 	await splitter.dblclick();
  45  | 	expect(await width()).toBe(252);
  46  | 
  47  | 	// 再拖一次，刷新后仍然是拖动后的宽度。
  48  | 	const box2 = await splitter.boundingBox();
  49  | 	await page.mouse.move(must(box2).x + 3, must(box2).y + 200);
  50  | 	await page.mouse.down();
  51  | 	await page.mouse.move(must(box2).x + 43, must(box2).y + 200, { steps: 4 });
  52  | 	await page.mouse.up();
  53  | 	const persisted = await width();
  54  | 	expect(persisted).toBeGreaterThan(252);
  55  | 
  56  | 	await page.reload();
  57  | 	expect(await width()).toBe(persisted);
  58  | });
  59  | 
  60  | test("narrow layout uses sidebar and agent drawers", async ({ page }) => {
  61  | 	await page.setViewportSize({ width: 720, height: 800 });
  62  | 	await page.goto("/ui/");
  63  | 
  64  | 	const sidebar = page.locator(".sidebar").first();
  65  | 	await expect(page.getByTestId("sidebar-toggle")).toBeVisible();
  66  | 	await expect(page.getByTestId("splitter-left")).toBeHidden();
  67  | 
  68  | 	await page.getByTestId("sidebar-toggle").click();
  69  | 	await expect(page.getByTestId("drawer-backdrop")).toBeVisible();
  70  | 	await expect(sidebar).toBeInViewport();
  71  | 
  72  | 	await page
  73  | 		.getByTestId("drawer-backdrop")
  74  | 		.click({ position: { x: 620, y: 400 } });
  75  | 	await expect(page.getByTestId("drawer-backdrop")).toHaveCount(0);
  76  | 
  77  | 	await page.getByTestId("agent-toggle").click();
  78  | 	await expect(page.locator(".agent-dock")).toBeInViewport();
  79  | 	await page.keyboard.press("Escape");
  80  | 	await expect(page.getByTestId("drawer-backdrop")).toHaveCount(0);
  81  | });
  82  | 
  83  | test("review card opens a detail drawer with history and safe purge", async ({
  84  | 	page,
  85  | }) => {
> 86  | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  87  | 	await newProject(page, `REVDETAIL-${Date.now()}`);
  88  | 	await page.getByLabel("导入素材").setInputFiles([
  89  | 		{ name: "keep.png", mimeType: "image/png", buffer: PNG },
  90  | 		{
  91  | 			name: "drop.txt",
  92  | 			mimeType: "text/plain",
  93  | 			buffer: Buffer.from("第二段字幕"),
  94  | 		},
  95  | 	]);
  96  | 	await expect(page.locator(".asset-list li")).toHaveCount(2);
  97  | 
  98  | 	await page.getByTestId("tab-review").click();
  99  | 	await expect(page.locator(".review-card")).toHaveCount(2);
  100 | 	const card = page.locator(".review-card").first();
  101 | 	expect(await card.evaluate((node) => getComputedStyle(node).display)).toBe(
  102 | 		"grid",
  103 | 	);
  104 | 	const shotBox = await card.locator(".review-shot").boundingBox();
  105 | 	const infoBox = await card.locator(".review-card-info").boundingBox();
  106 | 	const cardBox = await card.boundingBox();
  107 | 	expect(cardBox).not.toBeNull();
  108 | 	expect(shotBox).not.toBeNull();
  109 | 	expect(infoBox).not.toBeNull();
  110 | 	expect(must(cardBox).height).toBeLessThan(220);
  111 | 	expect(must(infoBox).x).toBeGreaterThan(must(shotBox).x + 80);
  112 | 	await expect(card.locator(".label-form")).toHaveCount(0);
  113 | 
  114 | 	// 在「全部」里通过，素材不会从当前列表消失，方便确认状态立即回写。
  115 | 	await page.getByTestId("review-filter-all").click();
  116 | 	await page
  117 | 		.locator(".review-card")
  118 | 		.first()
  119 | 		.getByRole("button", { name: "详情" })
  120 | 		.click();
  121 | 	const detail = page.locator(".review-detail");
  122 | 	await expect(detail).toBeVisible();
  123 | 	await expect(detail).toContainText("image");
  124 | 
  125 | 	// 详情里通过 → 状态立即更新。
  126 | 	await detail.getByRole("button", { name: "通过", exact: true }).click();
  127 | 	await expect(detail.locator(".state")).toHaveText("approved");
  128 | 
  129 | 	// Esc 关闭。
  130 | 	await page.keyboard.press("Escape");
  131 | 	await expect(page.locator(".review-detail")).toHaveCount(0);
  132 | 
  133 | 	// 打回需要原因；已打回的素材才出现「彻底删除」，且要二次确认。
  134 | 	await page.getByTestId("review-filter-pending").click();
  135 | 	await expect(page.locator(".review-card")).toHaveCount(1);
  136 | 	const peak = page.locator(".review-card").first();
  137 | 	const filename = (await peak.locator(".asset-path").textContent()) ?? "";
  138 | 	await peak.getByRole("button", { name: "详情" }).click();
  139 | 	page.once("dialog", (dialog) => dialog.accept("构图不对"));
  140 | 	await page
  141 | 		.locator(".review-detail")
  142 | 		.getByRole("button", { name: "打回", exact: true })
  143 | 		.click();
  144 | 	await expect(page.locator(".review-detail")).toHaveCount(0);
  145 | 
  146 | 	await page.getByTestId("review-filter-rejected").click();
  147 | 	await expect(page.locator(".review-card")).toHaveCount(1);
  148 | 	await page
  149 | 		.locator(".review-card")
  150 | 		.first()
  151 | 		.getByRole("button", { name: "详情" })
  152 | 		.click();
  153 | 	await expect(page.locator(".review-detail")).toContainText(filename);
  154 | 
  155 | 	const purge = page.locator(".review-purge button");
  156 | 	await purge.click();
  157 | 	await expect(purge).toHaveText("确认彻底删除");
  158 | 	await purge.click();
  159 | 	await expect(page.locator(".review-detail")).toHaveCount(0);
  160 | 	await expect(page.locator(".review-card")).toHaveCount(0);
  161 | });
  162 | 
  163 | test("job desk lists workflow runs with input and state", async ({
  164 | 	page,
  165 | 	request,
  166 | }) => {
  167 | 	await page.goto("/ui/");
  168 | 	const project = `RUNS-${Date.now()}`;
  169 | 	await newProject(page, project);
  170 | 
  171 | 	const projects = (
  172 | 		await (await request.get("/api/v1/projects?limit=100")).json()
  173 | 	).data as Array<{
  174 | 		id: string;
  175 | 		name: string;
  176 | 	}>;
  177 | 	const projectId = must(projects.find((item) => item.name === project)).id;
  178 | 	const created = await request.post(
  179 | 		`/api/v1/projects/${projectId}/workflows`,
  180 | 		{
  181 | 			data: {
  182 | 				name: "任务页流程",
  183 | 				doc: {
  184 | 					nodes: [{ id: "n1", kind: "text", prompt: "写 {{input.topic}}" }],
  185 | 				},
  186 | 			},
```