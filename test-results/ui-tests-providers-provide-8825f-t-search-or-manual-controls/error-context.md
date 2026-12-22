# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/providers.spec.ts >> provider catalog auto-loads cached model types without search or manual controls
- Location: ui/tests/providers.spec.ts:7:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  67  | 									confidence: 20,
  68  | 									reason: "无法从模型名或响应元数据判断类型，请确认模型用途",
  69  | 									capabilities: [],
  70  | 									input_modalities: [],
  71  | 									output_modalities: [],
  72  | 									capability_edges: [],
  73  | 									needs_review: true,
  74  | 									source: "remote",
  75  | 								},
  76  | 							],
  77  | 							models_error: null,
  78  | 							models_fetched_at: 1_760_000_000_000,
  79  | 							models_from_cache: true,
  80  | 						},
  81  | 						{
  82  | 							id: "ark",
  83  | 							name: "火山引擎方舟",
  84  | 							base_url: "https://ark.cn-beijing.volces.com/api/v3",
  85  | 							key_env: "ARK_API_KEY",
  86  | 							key_present: false,
  87  | 							key_hint: null,
  88  | 							docs_url: "https://www.volcengine.com/docs/82379",
  89  | 							summary:
  90  | 								"豆包文本/视觉、Seedream 图片、Seedance 视频，兼容 OpenAI 协议。",
  91  | 							default_models: [],
  92  | 							configured_roles: [],
  93  | 							models: [
  94  | 								{
  95  | 									id: "doubao-seed-2-0-lite-260428",
  96  | 									model_type: "text",
  97  | 									call_method: "chat_completions",
  98  | 									confidence: 88,
  99  | 									reason: "仓库价格表中的已知默认模型，非在线获取结果",
  100 | 									capabilities: ["text"],
  101 | 									input_modalities: ["text"],
  102 | 									output_modalities: ["text"],
  103 | 									capability_edges: ["text->text"],
  104 | 									needs_review: false,
  105 | 									source: "preset",
  106 | 								},
  107 | 							],
  108 | 							models_error:
  109 | 								"未设置环境变量 ARK_API_KEY，无法在线获取；仅列出内置已知模型",
  110 | 							models_fetched_at: null,
  111 | 							models_from_cache: false,
  112 | 						},
  113 | 						{
  114 | 							id: "minimax",
  115 | 							name: "MiniMax",
  116 | 							base_url: "https://api.minimaxi.com/v1",
  117 | 							key_env: "MINIMAX_API_KEY",
  118 | 							key_present: false,
  119 | 							key_hint: null,
  120 | 							docs_url: "https://platform.minimaxi.com/document",
  121 | 							summary: "MiniMax 文本、语音与 Hailuo/H3 视频。",
  122 | 							default_models: [],
  123 | 							configured_roles: [],
  124 | 							models: [],
  125 | 							models_error: null,
  126 | 							models_fetched_at: null,
  127 | 							models_from_cache: false,
  128 | 						},
  129 | 						{
  130 | 							id: "deepseek",
  131 | 							name: "DeepSeek",
  132 | 							base_url: "https://api.deepseek.com/v1",
  133 | 							key_env: "DEEPSEEK_API_KEY",
  134 | 							key_present: true,
  135 | 							key_hint: "sk-d****",
  136 | 							docs_url: "https://api-docs.deepseek.com/",
  137 | 							summary:
  138 | 								"DeepSeek 对话与推理模型，兼容 OpenAI Chat Completions。",
  139 | 							default_models: [],
  140 | 							configured_roles: [],
  141 | 							models: [
  142 | 								{
  143 | 									id: "deepseek-chat",
  144 | 									model_type: "text",
  145 | 									call_method: "chat_completions",
  146 | 									confidence: 88,
  147 | 									reason:
  148 | 										"模型名/元数据表明是文本对话模型，走 Chat Completions",
  149 | 									capabilities: ["text"],
  150 | 									input_modalities: ["text"],
  151 | 									output_modalities: ["text"],
  152 | 									capability_edges: ["text->text"],
  153 | 									needs_review: false,
  154 | 									source: "remote",
  155 | 								},
  156 | 							],
  157 | 							models_error: null,
  158 | 							models_fetched_at: 1_760_000_050_000,
  159 | 							models_from_cache: true,
  160 | 						},
  161 | 					],
  162 | 				},
  163 | 			}),
  164 | 		});
  165 | 	});
  166 | 
> 167 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  168 | 	await page.getByTestId("tab-config").click();
  169 | 	await page.getByTestId("config-cat-providers").click();
  170 | 
  171 | 	await expect(page.getByTestId("provider-card-bailian")).toBeVisible();
  172 | 	await expect(page.getByTestId("provider-card-ark")).toBeVisible();
  173 | 	await expect(page.getByTestId("provider-card-minimax")).toBeVisible();
  174 | 	await expect(page.getByTestId("provider-card-deepseek")).toBeVisible();
  175 | 	await expect(page.locator(".provider-card")).toHaveCount(4);
  176 | 	await expect(page.locator(".model-card")).toHaveCount(0);
  177 | 	await expect(page.getByText("剧本、提示词、分镜描述")).toHaveCount(0);
  178 | 
  179 | 	// 打开页面即自动请求目录与缓存模型列表，不需要点击任何按钮。
  180 | 	await expect.poll(() => catalogCalls).toBeGreaterThan(0);
  181 | 	await expect(page.getByTestId("provider-card-bailian")).toContainText(
  182 | 		"DASHSCOPE_API_KEY",
  183 | 	);
  184 | 	await expect(page.getByTestId("provider-card-bailian")).toContainText(/缓存/);
  185 | 	await expect(page.getByTestId("provider-card-ark")).toContainText(
  186 | 		"火山引擎方舟",
  187 | 	);
  188 | 	await expect(page.getByTestId("provider-card-ark")).toContainText(
  189 | 		"未设置环境变量 ARK_API_KEY",
  190 | 	);
  191 | 	await expect(page.getByTestId("provider-card-minimax")).toContainText(
  192 | 		/暂无模型/,
  193 | 	);
  194 | 
  195 | 	const bailianModels = page.getByTestId("provider-models-bailian");
  196 | 	const visionRow = page.getByTestId("provider-model-bailian-qwen-vl-max");
  197 | 	await expect(bailianModels).toBeVisible();
  198 | 	await expect(bailianModels).not.toHaveAttribute("open", "");
  199 | 	await expect(bailianModels.locator("summary")).toContainText(/模型/);
  200 | 	await expect(bailianModels.locator("summary")).toContainText("共 3 个");
  201 | 	await expect(bailianModels.locator("summary")).toContainText("在线 3");
  202 | 	await expect(visionRow).toBeHidden();
  203 | 
  204 | 	const arkModels = page.getByTestId("provider-models-ark");
  205 | 	await expect(arkModels).not.toHaveAttribute("open", "");
  206 | 	await expect(arkModels.locator("summary")).toContainText("共 1 个");
  207 | 	await expect(arkModels.locator("summary")).toContainText("内置 1");
  208 | 	await expect(page.getByTestId("provider-models-minimax")).toHaveCount(0);
  209 | 
  210 | 	await bailianModels.locator("summary").click();
  211 | 	await expect(bailianModels).toHaveAttribute("open", "");
  212 | 	await expect(visionRow).toBeVisible();
  213 | 	await expect(visionRow).toContainText("vision");
  214 | 	await expect(visionRow).toContainText("chat_completions");
  215 | 	await expect(visionRow).toContainText("text / vision");
  216 | 	await expect(visionRow).toContainText("text → text / image → text");
  217 | 	await expect(visionRow).toContainText("93%");
  218 | 	await expect(visionRow).toContainText("在线");
  219 | 
  220 | 	const embeddingRow = page.getByTestId(
  221 | 		"provider-model-bailian-text-embedding-v4",
  222 | 	);
  223 | 	await expect(embeddingRow).toContainText("embedding");
  224 | 	await expect(embeddingRow).toContainText("embeddings");
  225 | 	await expect(embeddingRow).toContainText("需确认");
  226 | 
  227 | 	const unknownRow = page.getByTestId("provider-model-bailian-mystery-model");
  228 | 	await expect(unknownRow).toContainText("unknown");
  229 | 	await expect(unknownRow).toContainText("需确认");
  230 | 
  231 | 	await bailianModels.locator("summary").click();
  232 | 	await expect(bailianModels).not.toHaveAttribute("open", "");
  233 | 	await expect(visionRow).toBeHidden();
  234 | 
  235 | 	// 不提供搜索模型按钮、手选角色或应用按钮。
  236 | 	await expect(page.getByTestId("provider-search-bailian")).toHaveCount(0);
  237 | 	await expect(page.getByText("搜索模型")).toHaveCount(0);
  238 | 	for (const id of ["bailian", "ark", "minimax", "deepseek"]) {
  239 | 		await expect(
  240 | 			page.getByTestId(`provider-card-${id}`).locator("button, input, select"),
  241 | 		).toHaveCount(0);
  242 | 	}
  243 | 	expect(modelWrites).toBe(0);
  244 | });
  245 | 
```