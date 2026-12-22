import { expect, test } from "@playwright/test";
import { must } from "../src/shared/must";
import { createProject } from "./helpers";

test("blockout template renders a png into assets", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	const webgl = await page.evaluate(() => {
		const probe = document.createElement("canvas");
		return Boolean(probe.getContext("webgl2") || probe.getContext("webgl"));
	});
	test.skip(!webgl, "headless browser has no WebGL");

	const name = `BLOCKOUT-${Date.now()}`;
	await createProject(page, name);

	await page.getByRole("button", { name: "3D" }).click();
	await expect(page.getByRole("heading", { name: "3D 白模" })).toBeVisible();
	await expect(page.locator(".blockout-viewer canvas")).toBeVisible();

	await page.getByRole("button", { name: "载入模板" }).click();
	await page.getByRole("button", { name: "保存白模" }).click();
	await expect(page.getByText(/已保存 revision 1/)).toBeVisible();

	await page.getByLabel("出图尺寸").selectOption("1024x1024");
	await page.getByLabel("出图通道").selectOption("depth");
	await page.getByRole("button", { name: "当前视角出图" }).click();
	await expect(page.getByText(/已导出 1 张/)).toBeVisible({ timeout: 20000 });
	await expect(page.locator(".blockout-export img")).toBeVisible();

	// 回到工作台，素材库里应多出一张白模出图。
	await page.getByRole("button", { name: "剪辑" }).click();
	await expect(page.locator(".asset-row")).toHaveCount(1);

	const projects = await request.get("/api/v1/projects");
	const list = (await projects.json()) as {
		data: Array<{ id: string; name: string }>;
	};
	const project = list.data.find((item) => item.name === name);
	expect(project).toBeTruthy();
	const assets = await request.get(
		`/api/v1/projects/${must(project).id}/assets`,
	);
	const assetList = (await assets.json()) as {
		data: Array<{ id: string; kind: string }>;
	};
	expect(assetList.data).toHaveLength(1);
	expect(assetList.data[0].kind).toBe("image");
	const labels = await request.get(
		`/api/v1/assets/${assetList.data[0].id}/labels`,
	);
	const labelList = (await labels.json()) as {
		data: Array<{ key: string; value: string }>;
	};
	expect(
		labelList.data.some(
			(label) => label.key === "origin" && label.value === "blockout",
		),
	).toBe(true);
	expect(
		labelList.data.some(
			(label) => label.key === "blockout_channel" && label.value === "depth",
		),
	).toBe(true);
});

test("blockout keyframe export writes animated frames", async ({
	page,
	request,
}) => {
	await page.goto("/ui/");
	const webgl = await page.evaluate(() => {
		const probe = document.createElement("canvas");
		return Boolean(probe.getContext("webgl2") || probe.getContext("webgl"));
	});
	test.skip(!webgl, "headless browser has no WebGL");

	const name = `SHAKE-${Date.now()}`;
	await createProject(page, name);

	await page.getByRole("button", { name: "3D" }).click();
	await expect(page.getByRole("heading", { name: "3D 白模" })).toBeVisible();
	await page.getByRole("button", { name: "载入模板" }).click();
	// 模板自带 2 个运镜关键帧。
	await expect(page.getByLabel("运镜时间")).toBeVisible();

	await page.getByLabel("出图模式").selectOption("keys");
	await page.getByLabel("出图通道").selectOption("rgb");
	await page.getByRole("button", { name: "导出运镜" }).click();
	await expect(page.getByText("已导出 2 张", { exact: false })).toBeVisible({
		timeout: 30000,
	});

	const projects = await request.get("/api/v1/projects");
	const list = (await projects.json()) as {
		data: Array<{ id: string; name: string }>;
	};
	const project = list.data.find((item) => item.name === name);
	expect(project).toBeTruthy();
	const assets = await request.get(
		`/api/v1/projects/${must(project).id}/assets`,
	);
	const assetList = (await assets.json()) as {
		data: Array<{ id: string; kind: string }>;
	};
	expect(assetList.data).toHaveLength(2);
	expect(assetList.data.every((asset) => asset.kind === "image")).toBe(true);

	const indexTags: string[] = [];
	for (const asset of assetList.data) {
		const labels = await request.get(`/api/v1/assets/${asset.id}/labels`);
		const labelList = (await labels.json()) as {
			data: Array<{ key: string; value: string }>;
		};
		expect(
			labelList.data.some(
				(label) => label.key === "blockout_anim" && label.value === "key",
			),
		).toBe(true);
		const index = labelList.data.find(
			(label) => label.key === "blockout_key_index",
		);
		expect(index).toBeTruthy();
		indexTags.push(must(index).value);
		expect(
			labelList.data.some((label) => label.key === "blockout_time_ms"),
		).toBe(true);
	}
	expect(indexTags.sort()).toEqual(["0", "1"]);
});

test("blockout sequence composes a video asset", async ({ page, request }) => {
	test.setTimeout(120000);
	await page.goto("/ui/");
	const webgl = await page.evaluate(() => {
		const probe = document.createElement("canvas");
		return Boolean(probe.getContext("webgl2") || probe.getContext("webgl"));
	});
	test.skip(!webgl, "headless browser has no WebGL");

	const name = `BLOCKOUT-VIDEO-${Date.now()}`;
	await createProject(page, name);

	await page.getByRole("button", { name: "3D" }).click();
	await expect(page.getByRole("heading", { name: "3D 白模" })).toBeVisible();
	await page.getByRole("button", { name: "载入模板" }).click();

	await page.getByLabel("出图模式").selectOption("sequence");
	await page.getByLabel("序列帧率").selectOption("6");
	await page.getByLabel("出图尺寸").selectOption("1024x1024");
	await page.getByLabel("出图通道").selectOption("rgb");
	await page.getByRole("button", { name: "导出运镜" }).click();
	await expect(page.getByText("已导出 19 张", { exact: false })).toBeVisible({
		timeout: 60000,
	});

	await page.getByRole("button", { name: /合成视频（19 帧/ }).click();
	await expect(page.locator(".blockout-export video")).toBeVisible({
		timeout: 60000,
	});
	await expect(page.getByText("已入库", { exact: false })).toBeVisible();

	const projects = await request.get("/api/v1/projects");
	const list = (await projects.json()) as {
		data: Array<{ id: string; name: string }>;
	};
	const project = list.data.find((item) => item.name === name);
	expect(project).toBeTruthy();
	const assets = await request.get(
		`/api/v1/projects/${must(project).id}/assets`,
	);
	const assetList = (await assets.json()) as {
		data: Array<{ id: string; kind: string }>;
	};
	const videos = assetList.data.filter((asset) => asset.kind === "video");
	expect(videos).toHaveLength(1);

	const labels = await request.get(`/api/v1/assets/${videos[0].id}/labels`);
	const labelList = (await labels.json()) as {
		data: Array<{ key: string; value: string }>;
	};
	const labelValue = (key: string) =>
		labelList.data.find((label) => label.key === key)?.value;
	expect(labelValue("origin")).toBe("blockout");
	expect(labelValue("blockout_anim")).toBe("sequence");
	expect(labelValue("blockout_channel")).toBe("rgb");
	expect(labelValue("blockout_fps")).toBe("6");
	expect(labelValue("blockout_frames")).toBe("19");
	expect(labelValue("blockout_duration_ms")).toBe("3166");
});

test("blockout wheel moves the camera and keyframe editor updates animation", async ({
	page,
}) => {
	test.setTimeout(60000);
	await page.goto("/ui/");
	const webgl = await page.evaluate(() => {
		const probe = document.createElement("canvas");
		return Boolean(probe.getContext("webgl2") || probe.getContext("webgl"));
	});
	test.skip(!webgl, "headless browser has no WebGL");

	await createProject(page, `BLOCKOUT-EDIT-${Date.now()}`);
	await page.getByRole("button", { name: "3D" }).click();
	await expect(page.getByRole("heading", { name: "3D 白模" })).toBeVisible();
	await page.getByRole("button", { name: "载入模板" }).click();

	const sceneField = page.getByLabel("白模场景 JSON");
	const readScene = async () =>
		JSON.parse(await sceneField.inputValue()) as {
			anim?: {
				fps: number;
				keys: Array<{
					time_s: number;
					position: number[];
					target: number[];
					fov?: number | null;
				}>;
			};
		};
	const initial = await readScene();
	const firstPosition = initial.anim?.keys[0].position.slice();
	expect(firstPosition).toEqual([5, 4, 8]);

	const canvas = page.locator(".blockout-viewer canvas");
	await expect(canvas).toBeVisible();
	await canvas.hover();
	await page.mouse.wheel(0, -320);
	await page.getByRole("button", { name: "捕获当前视角" }).click();
	const afterWheel = await readScene();
	expect(afterWheel.anim?.keys[0].position).not.toEqual(firstPosition);

	await page.getByTestId("blockout-key-0").click();
	await page.getByLabel("关键帧 FOV").fill("60");
	await expect.poll(async () => (await readScene()).anim?.keys[0].fov).toBe(60);
	await page.getByLabel("运镜时间").fill("1.5");
	await page.getByRole("button", { name: "固定视角" }).click();
	await page.getByRole("button", { name: "捕获当前视角" }).click();
	await expect(page.getByText("3 个关键帧", { exact: true })).toBeVisible();

	await page.getByRole("button", { name: "删除关键帧" }).click();
	await expect(page.getByText("2 个关键帧", { exact: true })).toBeVisible();

	await page.getByRole("button", { name: "跟随视角" }).click();
	await expect(page.getByRole("button", { name: "跟随视角" })).toHaveAttribute(
		"aria-pressed",
		"true",
	);
	await page.getByRole("button", { name: "播放" }).click();
	await expect(page.getByRole("button", { name: "暂停" })).toBeVisible();
	await page.getByRole("button", { name: "暂停" }).click();
});
