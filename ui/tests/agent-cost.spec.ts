import { expect, test } from "@playwright/test";

const SESSION = {
	id: "00000000-0000-0000-0000-000000000001",
	project_id: null,
	title: "费用测试",
	created_at: 1,
	updated_at: 1,
};

const ASK = {
	id: "cost_test_1",
	summary: "Agent 对话「费用测试」第 1 轮模型调用",
	total: 0.02,
	currency: "CNY",
	confidence: "fallback",
	source: "embedded v1",
	note: "价格表没有该模型，按保守默认价估算",
	items: [
		{
			label: "cloud-unknown 单次调用",
			quantity: 1,
			unit: "次",
			unit_price: 0.02,
			subtotal: 0.02,
		},
	],
	local_available: false,
	local_reason: "需要先在配置页把 models/text 指向本机 loopback 模型",
	created_at: 1,
};

test("cost confirmation dialog appears and cancel reaches the gateway", async ({
	page,
}) => {
	let pending = true;
	let asked = false;
	let decision: { decision?: string } | null = null;
	let releaseChat: (() => void) | null = null;
	const projectResponse = await page.request.post("/api/v1/projects", {
		data: { name: `COST-${Date.now()}` },
	});
	expect(projectResponse.ok()).toBeTruthy();
	const projectId = (await projectResponse.json()).data.id as string;
	const session = { ...SESSION, project_id: projectId };

	await page.addInitScript((id) => {
		window.localStorage.setItem("sdw.project.id", id);
	}, projectId);

	await page.route("**/api/v1/agent/**", async (route) => {
		const url = new URL(route.request().url());
		const method = route.request().method();
		const reply = (body: unknown, status = 200) =>
			route.fulfill({
				status,
				contentType: "application/json",
				body: JSON.stringify(body),
			});

		if (url.pathname === "/api/v1/agent/tools") {
			return reply({
				data: [
					{
						name: "db_query",
						description: "查询当前工作区数据库",
						parameters: { type: "object" },
					},
				],
				meta: {},
			});
		}
		if (url.pathname === "/api/v1/agent/sessions" && method === "GET") {
			return reply({ data: [session], meta: {} });
		}
		if (url.pathname === "/api/v1/agent/sessions" && method === "POST") {
			return reply({ data: session, meta: {} });
		}
		if (url.pathname === `/api/v1/agent/sessions/${session.id}`) {
			return reply({ data: { session, messages: [] }, meta: {} });
		}
		if (url.pathname.endsWith("/messages") && method === "GET") {
			return reply({ data: [], meta: {} });
		}
		if (url.pathname.endsWith("/messages") && method === "POST") {
			asked = true;
			// 挂起，模拟服务端等待用户确认。
			await new Promise<void>((resolve) => {
				releaseChat = resolve;
			});
			return reply(
				{
					error: {
						code: "unavailable",
						message: "已取消云端模型调用，未产生费用",
					},
				},
				503,
			);
		}
		return route.continue();
	});

	await page.route("**/api/v1/cost/**", async (route) => {
		const url = new URL(route.request().url());
		const reply = (body: unknown) =>
			route.fulfill({
				status: 200,
				contentType: "application/json",
				body: JSON.stringify(body),
			});

		if (url.pathname === "/api/v1/cost/pending") {
			return reply({ data: asked && pending ? [ASK] : [], meta: {} });
		}
		if (url.pathname === "/api/v1/cost/budget") {
			return reply({
				data: {
					currency: "CNY",
					monthly_cap: 200,
					spent: 12.5,
					remaining: 187.5,
				},
				meta: {},
			});
		}
		if (url.pathname === "/api/v1/cost/cost_test_1/decision") {
			decision = route.request().postDataJSON() as { decision?: string };
			pending = false;
			releaseChat?.();
			releaseChat = null;
			return reply({ data: { accepted: true }, meta: {} });
		}
		return route.continue();
	});

	await page.goto("/ui/");
	await expect(
		page.getByRole("complementary", { name: "Agent 聊天栏" }),
	).toBeVisible();
	await page.getByRole("button", { name: "新对话" }).click();

	await page.getByPlaceholder(/输入消息/).fill("走云端");
	await page.getByRole("button", { name: "发送" }).click();

	await expect(page.getByRole("dialog")).toBeVisible();
	await expect(page.getByText("确认云端花费")).toBeVisible();
	await expect(page.getByText("CNY 0.0200")).toBeVisible();
	await expect(page.getByText("保守默认价（必须确认）")).toBeVisible();
	await expect(page.getByText(/本月已用 CNY 12\.50/)).toBeVisible();

	await page.getByRole("button", { name: "取消" }).click();
	await expect.poll(() => decision?.decision).toBe("cancel");
	await expect(page.getByRole("dialog")).toBeHidden();
	await page.getByRole("button", { name: /Agent 过程/ }).click();
	await expect(page.getByText(/已取消云端模型调用/)).toBeVisible();
});
