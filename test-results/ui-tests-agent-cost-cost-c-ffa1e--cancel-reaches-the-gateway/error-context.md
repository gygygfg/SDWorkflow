# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/agent-cost.spec.ts >> cost confirmation dialog appears and cancel reaches the gateway
- Location: ui/tests/agent-cost.spec.ts:33:1

# Error details

```
TypeError: apiRequestContext.post: Invalid URL
```

# Test source

```ts
  1   | import { expect, test } from "@playwright/test";
  2   | 
  3   | const SESSION = {
  4   | 	id: "00000000-0000-0000-0000-000000000001",
  5   | 	project_id: null,
  6   | 	title: "费用测试",
  7   | 	created_at: 1,
  8   | 	updated_at: 1,
  9   | };
  10  | 
  11  | const ASK = {
  12  | 	id: "cost_test_1",
  13  | 	summary: "Agent 对话「费用测试」第 1 轮模型调用",
  14  | 	total: 0.02,
  15  | 	currency: "CNY",
  16  | 	confidence: "fallback",
  17  | 	source: "embedded v1",
  18  | 	note: "价格表没有该模型，按保守默认价估算",
  19  | 	items: [
  20  | 		{
  21  | 			label: "cloud-unknown 单次调用",
  22  | 			quantity: 1,
  23  | 			unit: "次",
  24  | 			unit_price: 0.02,
  25  | 			subtotal: 0.02,
  26  | 		},
  27  | 	],
  28  | 	local_available: false,
  29  | 	local_reason: "需要先在配置页把 models/text 指向本机 loopback 模型",
  30  | 	created_at: 1,
  31  | };
  32  | 
  33  | test("cost confirmation dialog appears and cancel reaches the gateway", async ({
  34  | 	page,
  35  | }) => {
  36  | 	let pending = true;
  37  | 	let asked = false;
  38  | 	let decision: { decision?: string } | null = null;
  39  | 	let releaseChat: (() => void) | null = null;
> 40  | 	const projectResponse = await page.request.post("/api/v1/projects", {
      |                                             ^ TypeError: apiRequestContext.post: Invalid URL
  41  | 		data: { name: `COST-${Date.now()}` },
  42  | 	});
  43  | 	expect(projectResponse.ok()).toBeTruthy();
  44  | 	const projectId = (await projectResponse.json()).data.id as string;
  45  | 	const session = { ...SESSION, project_id: projectId };
  46  | 
  47  | 	await page.addInitScript((id) => {
  48  | 		window.localStorage.setItem("sdw.project.id", id);
  49  | 	}, projectId);
  50  | 
  51  | 	await page.route("**/api/v1/agent/**", async (route) => {
  52  | 		const url = new URL(route.request().url());
  53  | 		const method = route.request().method();
  54  | 		const reply = (body: unknown, status = 200) =>
  55  | 			route.fulfill({
  56  | 				status,
  57  | 				contentType: "application/json",
  58  | 				body: JSON.stringify(body),
  59  | 			});
  60  | 
  61  | 		if (url.pathname === "/api/v1/agent/tools") {
  62  | 			return reply({
  63  | 				data: [
  64  | 					{
  65  | 						name: "db_query",
  66  | 						description: "查询当前工作区数据库",
  67  | 						parameters: { type: "object" },
  68  | 					},
  69  | 				],
  70  | 				meta: {},
  71  | 			});
  72  | 		}
  73  | 		if (url.pathname === "/api/v1/agent/sessions" && method === "GET") {
  74  | 			return reply({ data: [session], meta: {} });
  75  | 		}
  76  | 		if (url.pathname === "/api/v1/agent/sessions" && method === "POST") {
  77  | 			return reply({ data: session, meta: {} });
  78  | 		}
  79  | 		if (url.pathname === `/api/v1/agent/sessions/${session.id}`) {
  80  | 			return reply({ data: { session, messages: [] }, meta: {} });
  81  | 		}
  82  | 		if (url.pathname.endsWith("/messages") && method === "GET") {
  83  | 			return reply({ data: [], meta: {} });
  84  | 		}
  85  | 		if (url.pathname.endsWith("/messages") && method === "POST") {
  86  | 			asked = true;
  87  | 			// 挂起，模拟服务端等待用户确认。
  88  | 			await new Promise<void>((resolve) => {
  89  | 				releaseChat = resolve;
  90  | 			});
  91  | 			return reply(
  92  | 				{
  93  | 					error: {
  94  | 						code: "unavailable",
  95  | 						message: "已取消云端模型调用，未产生费用",
  96  | 					},
  97  | 				},
  98  | 				503,
  99  | 			);
  100 | 		}
  101 | 		return route.continue();
  102 | 	});
  103 | 
  104 | 	await page.route("**/api/v1/cost/**", async (route) => {
  105 | 		const url = new URL(route.request().url());
  106 | 		const reply = (body: unknown) =>
  107 | 			route.fulfill({
  108 | 				status: 200,
  109 | 				contentType: "application/json",
  110 | 				body: JSON.stringify(body),
  111 | 			});
  112 | 
  113 | 		if (url.pathname === "/api/v1/cost/pending") {
  114 | 			return reply({ data: asked && pending ? [ASK] : [], meta: {} });
  115 | 		}
  116 | 		if (url.pathname === "/api/v1/cost/budget") {
  117 | 			return reply({
  118 | 				data: {
  119 | 					currency: "CNY",
  120 | 					monthly_cap: 200,
  121 | 					spent: 12.5,
  122 | 					remaining: 187.5,
  123 | 				},
  124 | 				meta: {},
  125 | 			});
  126 | 		}
  127 | 		if (url.pathname === "/api/v1/cost/cost_test_1/decision") {
  128 | 			decision = route.request().postDataJSON() as { decision?: string };
  129 | 			pending = false;
  130 | 			releaseChat?.();
  131 | 			releaseChat = null;
  132 | 			return reply({ data: { accepted: true }, meta: {} });
  133 | 		}
  134 | 		return route.continue();
  135 | 	});
  136 | 
  137 | 	await page.goto("/ui/");
  138 | 	await expect(
  139 | 		page.getByRole("complementary", { name: "Agent 聊天栏" }),
  140 | 	).toBeVisible();
```