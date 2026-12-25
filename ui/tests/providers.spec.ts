import { expect, test } from "@playwright/test";

/**
 * 提供商配置页：只展示阿里百炼 / 火山引擎方舟 / MiniMax / DeepSeek 四家；
 * 进入页面自动读取缓存后的模型列表与参数类型，不提供搜索按钮或手动设置入口。
 */
test("provider catalog auto-loads cached model types without search or manual controls", async ({
	page,
}) => {
	let catalogCalls = 0;
	let modelWrites = 0;
	await page.route("**/api/v1/config/models/*", async (route) => {
		if (route.request().method() === "PUT") modelWrites += 1;
		await route.continue();
	});
	await page.route("**/api/v1/providers/catalog", async (route) => {
		catalogCalls += 1;
		await route.fulfill({
			status: 200,
			contentType: "application/json",
			body: JSON.stringify({
				data: {
					providers: [
						{
							id: "bailian",
							name: "阿里百炼",
							base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
							key_env: "DASHSCOPE_API_KEY",
							key_present: true,
							key_hint: "sk-a****",
							docs_url: "https://help.aliyun.com/zh/model-studio/",
							summary: "通义千问文本/视觉、万相图片与视频，兼容 OpenAI 协议。",
							default_models: [],
							configured_roles: [],
							models: [
								{
									id: "qwen-vl-max",
									model_type: "vision",
									call_method: "chat_completions",
									confidence: 93,
									reason:
										"模型名/元数据表明支持图像理解，可走 Chat Completions",
									capabilities: ["text", "vision"],
									input_modalities: ["text", "image"],
									output_modalities: ["text"],
									capability_edges: ["text->text", "image->text"],
									needs_review: false,
									source: "remote",
									available: true,
									availability_checked_at: 1_760_000_000_100,
								},
								{
									id: "text-embedding-v4",
									model_type: "embedding",
									call_method: "embeddings",
									confidence: 95,
									reason: "模型名/元数据包含 embedding 特征",
									capabilities: ["embedding"],
									input_modalities: ["text"],
									output_modalities: [],
									capability_edges: [],
									needs_review: true,
									source: "remote",
								},
								{
									id: "mystery-model",
									model_type: "unknown",
									call_method: "unknown",
									confidence: 20,
									reason: "无法从模型名或响应元数据判断类型，请确认模型用途",
									capabilities: [],
									input_modalities: [],
									output_modalities: [],
									capability_edges: [],
									needs_review: true,
									source: "remote",
									available: false,
									availability_checked_at: 1_760_000_000_200,
									availability_reason: "ModelNotOpen",
								},
							],
							models_error: null,
							models_fetched_at: 1_760_000_000_000,
							models_from_cache: true,
						},
						{
							id: "ark",
							name: "火山引擎方舟",
							base_url: "https://ark.cn-beijing.volces.com/api/v3",
							key_env: "ARK_API_KEY",
							key_present: false,
							key_hint: null,
							docs_url: "https://www.volcengine.com/docs/82379",
							summary:
								"豆包文本/视觉、Seedream 图片、Seedance 视频，兼容 OpenAI 协议。",
							default_models: [],
							configured_roles: [],
							models: [
								{
									id: "doubao-seed-2-0-lite-260428",
									model_type: "text",
									call_method: "chat_completions",
									confidence: 88,
									reason: "仓库价格表中的已知默认模型，非在线获取结果",
									capabilities: ["text"],
									input_modalities: ["text"],
									output_modalities: ["text"],
									capability_edges: ["text->text"],
									needs_review: false,
									source: "preset",
								},
							],
							models_error:
								"未设置环境变量 ARK_API_KEY，无法在线获取；仅列出内置已知模型",
							models_fetched_at: null,
							models_from_cache: false,
						},
						{
							id: "minimax",
							name: "MiniMax",
							base_url: "https://api.minimaxi.com/v1",
							key_env: "MINIMAX_API_KEY",
							key_present: false,
							key_hint: null,
							docs_url: "https://platform.minimaxi.com/document",
							summary: "MiniMax 文本、语音与 Hailuo/H3 视频。",
							default_models: [],
							configured_roles: [],
							models: [],
							models_error: null,
							models_fetched_at: null,
							models_from_cache: false,
						},
						{
							id: "deepseek",
							name: "DeepSeek",
							base_url: "https://api.deepseek.com/v1",
							key_env: "DEEPSEEK_API_KEY",
							key_present: true,
							key_hint: "sk-d****",
							docs_url: "https://api-docs.deepseek.com/",
							summary:
								"DeepSeek 对话与推理模型，兼容 OpenAI Chat Completions。",
							default_models: [],
							configured_roles: [],
							models: [
								{
									id: "deepseek-chat",
									model_type: "text",
									call_method: "chat_completions",
									confidence: 88,
									reason:
										"模型名/元数据表明是文本对话模型，走 Chat Completions",
									capabilities: ["text"],
									input_modalities: ["text"],
									output_modalities: ["text"],
									capability_edges: ["text->text"],
									needs_review: false,
									source: "remote",
								},
							],
							models_error: null,
							models_fetched_at: 1_760_000_050_000,
							models_from_cache: true,
						},
					],
				},
			}),
		});
	});

	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-providers").click();

	await expect(page.getByTestId("provider-card-bailian")).toBeVisible();
	await expect(page.getByTestId("provider-card-ark")).toBeVisible();
	await expect(page.getByTestId("provider-card-minimax")).toBeVisible();
	await expect(page.getByTestId("provider-card-deepseek")).toBeVisible();
	await expect(page.locator(".provider-card")).toHaveCount(4);
	await expect(page.locator(".model-card")).toHaveCount(0);
	await expect(page.getByText("剧本、提示词、分镜描述")).toHaveCount(0);

	// 打开页面即自动请求目录与缓存模型列表，不需要点击任何按钮。
	await expect.poll(() => catalogCalls).toBeGreaterThan(0);
	await expect(page.getByTestId("provider-card-bailian")).toContainText(
		"DASHSCOPE_API_KEY",
	);
	await expect(page.getByTestId("provider-card-bailian")).toContainText(/缓存/);
	await expect(page.getByTestId("provider-card-ark")).toContainText(
		"火山引擎方舟",
	);
	await expect(page.getByTestId("provider-card-ark")).toContainText(
		"未设置环境变量 ARK_API_KEY",
	);
	await expect(page.getByTestId("provider-card-minimax")).toContainText(
		/暂无模型/,
	);

	const bailianModels = page.getByTestId("provider-models-bailian");
	const visionRow = page.getByTestId("provider-model-bailian-qwen-vl-max");
	await expect(bailianModels).toBeVisible();
	await expect(bailianModels).not.toHaveAttribute("open", "");
	await expect(bailianModels.locator("summary")).toContainText(/模型/);
	await expect(bailianModels.locator("summary")).toContainText("共 3 个");
	await expect(bailianModels.locator("summary")).toContainText("在线 3");
	await expect(visionRow).toBeHidden();

	const arkModels = page.getByTestId("provider-models-ark");
	await expect(arkModels).not.toHaveAttribute("open", "");
	await expect(arkModels.locator("summary")).toContainText("共 1 个");
	await expect(arkModels.locator("summary")).toContainText("内置 1");
	await expect(page.getByTestId("provider-models-minimax")).toHaveCount(0);

	await bailianModels.locator("summary").click();
	await expect(bailianModels).toHaveAttribute("open", "");
	await expect(visionRow).toBeVisible();
	await expect(visionRow).toContainText("vision");
	await expect(visionRow).toContainText("chat_completions");
	await expect(visionRow).toContainText("text / vision");
	await expect(visionRow).toContainText("text → text / image → text");
	await expect(visionRow).toContainText("93%");
	await expect(visionRow).toContainText("在线");
	await expect(visionRow).toContainText("实测可用");

	const embeddingRow = page.getByTestId(
		"provider-model-bailian-text-embedding-v4",
	);
	await expect(embeddingRow).toContainText("embedding");
	await expect(embeddingRow).toContainText("embeddings");
	await expect(embeddingRow).toContainText("需确认");

	const unknownRow = page.getByTestId("provider-model-bailian-mystery-model");
	await expect(unknownRow).toContainText("unknown");
	await expect(unknownRow).toContainText("需确认");
	await expect(unknownRow).toContainText("运行时不可用");

	await bailianModels.locator("summary").click();
	await expect(bailianModels).not.toHaveAttribute("open", "");
	await expect(visionRow).toBeHidden();

	// 不提供搜索模型按钮、手选角色或应用按钮。
	await expect(page.getByTestId("provider-search-bailian")).toHaveCount(0);
	await expect(page.getByText("搜索模型")).toHaveCount(0);
	for (const id of ["bailian", "ark", "minimax", "deepseek"]) {
		await expect(
			page.getByTestId(`provider-card-${id}`).locator("button, input, select"),
		).toHaveCount(0);
	}
	expect(modelWrites).toBe(0);
});
