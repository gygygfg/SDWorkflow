# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/blockout.spec.ts >> blockout keyframe export writes animated frames
- Location: ui/tests/blockout.spec.ts:69:1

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
  5   | test("blockout template renders a png into assets", async ({
  6   | 	page,
  7   | 	request,
  8   | }) => {
  9   | 	await page.goto("/ui/");
  10  | 	const webgl = await page.evaluate(() => {
  11  | 		const probe = document.createElement("canvas");
  12  | 		return Boolean(probe.getContext("webgl2") || probe.getContext("webgl"));
  13  | 	});
  14  | 	test.skip(!webgl, "headless browser has no WebGL");
  15  | 
  16  | 	const name = `BLOCKOUT-${Date.now()}`;
  17  | 	await createProject(page, name);
  18  | 
  19  | 	await page.getByRole("button", { name: "3D" }).click();
  20  | 	await expect(page.getByRole("heading", { name: "3D 白模" })).toBeVisible();
  21  | 	await expect(page.locator(".blockout-viewer canvas")).toBeVisible();
  22  | 
  23  | 	await page.getByRole("button", { name: "载入模板" }).click();
  24  | 	await page.getByRole("button", { name: "保存白模" }).click();
  25  | 	await expect(page.getByText(/已保存 revision 1/)).toBeVisible();
  26  | 
  27  | 	await page.getByLabel("出图尺寸").selectOption("1024x1024");
  28  | 	await page.getByLabel("出图通道").selectOption("depth");
  29  | 	await page.getByRole("button", { name: "当前视角出图" }).click();
  30  | 	await expect(page.getByText(/已导出 1 张/)).toBeVisible({ timeout: 20000 });
  31  | 	await expect(page.locator(".blockout-export img")).toBeVisible();
  32  | 
  33  | 	// 回到工作台，素材库里应多出一张白模出图。
  34  | 	await page.getByRole("button", { name: "剪辑" }).click();
  35  | 	await expect(page.locator(".asset-row")).toHaveCount(1);
  36  | 
  37  | 	const projects = await request.get("/api/v1/projects");
  38  | 	const list = (await projects.json()) as {
  39  | 		data: Array<{ id: string; name: string }>;
  40  | 	};
  41  | 	const project = list.data.find((item) => item.name === name);
  42  | 	expect(project).toBeTruthy();
  43  | 	const assets = await request.get(
  44  | 		`/api/v1/projects/${must(project).id}/assets`,
  45  | 	);
  46  | 	const assetList = (await assets.json()) as {
  47  | 		data: Array<{ id: string; kind: string }>;
  48  | 	};
  49  | 	expect(assetList.data).toHaveLength(1);
  50  | 	expect(assetList.data[0].kind).toBe("image");
  51  | 	const labels = await request.get(
  52  | 		`/api/v1/assets/${assetList.data[0].id}/labels`,
  53  | 	);
  54  | 	const labelList = (await labels.json()) as {
  55  | 		data: Array<{ key: string; value: string }>;
  56  | 	};
  57  | 	expect(
  58  | 		labelList.data.some(
  59  | 			(label) => label.key === "origin" && label.value === "blockout",
  60  | 		),
  61  | 	).toBe(true);
  62  | 	expect(
  63  | 		labelList.data.some(
  64  | 			(label) => label.key === "blockout_channel" && label.value === "depth",
  65  | 		),
  66  | 	).toBe(true);
  67  | });
  68  | 
  69  | test("blockout keyframe export writes animated frames", async ({
  70  | 	page,
  71  | 	request,
  72  | }) => {
> 73  | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  74  | 	const webgl = await page.evaluate(() => {
  75  | 		const probe = document.createElement("canvas");
  76  | 		return Boolean(probe.getContext("webgl2") || probe.getContext("webgl"));
  77  | 	});
  78  | 	test.skip(!webgl, "headless browser has no WebGL");
  79  | 
  80  | 	const name = `SHAKE-${Date.now()}`;
  81  | 	await createProject(page, name);
  82  | 
  83  | 	await page.getByRole("button", { name: "3D" }).click();
  84  | 	await expect(page.getByRole("heading", { name: "3D 白模" })).toBeVisible();
  85  | 	await page.getByRole("button", { name: "载入模板" }).click();
  86  | 	// 模板自带 2 个运镜关键帧。
  87  | 	await expect(page.getByLabel("运镜时间")).toBeVisible();
  88  | 
  89  | 	await page.getByLabel("出图模式").selectOption("keys");
  90  | 	await page.getByLabel("出图通道").selectOption("rgb");
  91  | 	await page.getByRole("button", { name: "导出运镜" }).click();
  92  | 	await expect(page.getByText("已导出 2 张", { exact: false })).toBeVisible({
  93  | 		timeout: 30000,
  94  | 	});
  95  | 
  96  | 	const projects = await request.get("/api/v1/projects");
  97  | 	const list = (await projects.json()) as {
  98  | 		data: Array<{ id: string; name: string }>;
  99  | 	};
  100 | 	const project = list.data.find((item) => item.name === name);
  101 | 	expect(project).toBeTruthy();
  102 | 	const assets = await request.get(
  103 | 		`/api/v1/projects/${must(project).id}/assets`,
  104 | 	);
  105 | 	const assetList = (await assets.json()) as {
  106 | 		data: Array<{ id: string; kind: string }>;
  107 | 	};
  108 | 	expect(assetList.data).toHaveLength(2);
  109 | 	expect(assetList.data.every((asset) => asset.kind === "image")).toBe(true);
  110 | 
  111 | 	const indexTags: string[] = [];
  112 | 	for (const asset of assetList.data) {
  113 | 		const labels = await request.get(`/api/v1/assets/${asset.id}/labels`);
  114 | 		const labelList = (await labels.json()) as {
  115 | 			data: Array<{ key: string; value: string }>;
  116 | 		};
  117 | 		expect(
  118 | 			labelList.data.some(
  119 | 				(label) => label.key === "blockout_anim" && label.value === "key",
  120 | 			),
  121 | 		).toBe(true);
  122 | 		const index = labelList.data.find(
  123 | 			(label) => label.key === "blockout_key_index",
  124 | 		);
  125 | 		expect(index).toBeTruthy();
  126 | 		indexTags.push(must(index).value);
  127 | 		expect(
  128 | 			labelList.data.some((label) => label.key === "blockout_time_ms"),
  129 | 		).toBe(true);
  130 | 	}
  131 | 	expect(indexTags.sort()).toEqual(["0", "1"]);
  132 | });
  133 | 
  134 | test("blockout sequence composes a video asset", async ({ page, request }) => {
  135 | 	test.setTimeout(120000);
  136 | 	await page.goto("/ui/");
  137 | 	const webgl = await page.evaluate(() => {
  138 | 		const probe = document.createElement("canvas");
  139 | 		return Boolean(probe.getContext("webgl2") || probe.getContext("webgl"));
  140 | 	});
  141 | 	test.skip(!webgl, "headless browser has no WebGL");
  142 | 
  143 | 	const name = `BLOCKOUT-VIDEO-${Date.now()}`;
  144 | 	await createProject(page, name);
  145 | 
  146 | 	await page.getByRole("button", { name: "3D" }).click();
  147 | 	await expect(page.getByRole("heading", { name: "3D 白模" })).toBeVisible();
  148 | 	await page.getByRole("button", { name: "载入模板" }).click();
  149 | 
  150 | 	await page.getByLabel("出图模式").selectOption("sequence");
  151 | 	await page.getByLabel("序列帧率").selectOption("6");
  152 | 	await page.getByLabel("出图尺寸").selectOption("1024x1024");
  153 | 	await page.getByLabel("出图通道").selectOption("rgb");
  154 | 	await page.getByRole("button", { name: "导出运镜" }).click();
  155 | 	await expect(page.getByText("已导出 19 张", { exact: false })).toBeVisible({
  156 | 		timeout: 60000,
  157 | 	});
  158 | 
  159 | 	await page.getByRole("button", { name: /合成视频（19 帧/ }).click();
  160 | 	await expect(page.locator(".blockout-export video")).toBeVisible({
  161 | 		timeout: 60000,
  162 | 	});
  163 | 	await expect(page.getByText("已入库", { exact: false })).toBeVisible();
  164 | 
  165 | 	const projects = await request.get("/api/v1/projects");
  166 | 	const list = (await projects.json()) as {
  167 | 		data: Array<{ id: string; name: string }>;
  168 | 	};
  169 | 	const project = list.data.find((item) => item.name === name);
  170 | 	expect(project).toBeTruthy();
  171 | 	const assets = await request.get(
  172 | 		`/api/v1/projects/${must(project).id}/assets`,
  173 | 	);
```