import { expect, test } from "@playwright/test";

test("missing generation style opens ask_user in the Agent bar and submits a click", async ({
	page,
}) => {
	const projectResponse = await page.request.post("/api/v1/projects", {
		data: { name: `ASK-USER-${Date.now()}` },
	});
	expect(projectResponse.ok()).toBeTruthy();
	const projectId = (await projectResponse.json()).data.id as string;
	const now = Date.now();
	const session = {
		id: "00000000-0000-0000-0000-000000000011",
		project_id: projectId,
		title: "生成雨夜街景",
		identity: "assistant",
		created_at: now,
		updated_at: now,
	};
	const ask = {
		id: "ask_1",
		session_id: session.id,
		project_id: projectId,
		kind: "visual_style",
		question: "开始生成前，请选择绘画风格",
		detail:
			"当前工程还没有选择画风。选择后会自动写入项目设定，并继续创建这次生成作业。",
		options: [
			{
				value: "ink-cinema",
				label: "电影感水墨",
				description: "留白、飞白与电影镜头语言",
				group: "国风传统",
				preview_url: "/api/v1/styles/ink-cinema/frame",
			},
			{
				value: "flat-vector",
				label: "极简扁平",
				description: "留白、清晰边界和克制配色",
				group: "极简图形信息",
				preview_url: null,
			},
		],
		multiple: false,
		allow_cancel: true,
		created_at: now,
	};
	let answered = false;
	let answerBody: { selected?: string[]; cancelled?: boolean } | null = null;

	await page.addInitScript((id) => {
		window.localStorage.setItem("sdw.project.id", id);
		// 验证弹窗出现时会自动展开收起的 Agent 栏。
		window.localStorage.setItem("sdw.agent.collapsed", "1");
	}, projectId);

	await page.route("**/api/v1/agent/**", async (route) => {
		const url = new URL(route.request().url());
		const method = route.request().method();
		const reply = (body: unknown) =>
			route.fulfill({
				status: 200,
				contentType: "application/json",
				body: JSON.stringify(body),
			});
		if (url.pathname === "/api/v1/agent/tools" && method === "GET") {
			return reply({ data: [], meta: {} });
		}
		if (url.pathname === "/api/v1/agent/sessions" && method === "GET") {
			return reply({ data: [session], meta: {} });
		}
		if (
			url.pathname === `/api/v1/agent/sessions/${session.id}` &&
			method === "GET"
		) {
			return reply({ data: { session, messages: [] }, meta: {} });
		}
		if (
			url.pathname === "/api/v1/agent/user-asks/pending" &&
			method === "GET"
		) {
			return reply({ data: answered ? [] : [ask], meta: {} });
		}
		if (
			url.pathname === `/api/v1/agent/user-asks/${ask.id}/answer` &&
			method === "POST"
		) {
			answerBody = route.request().postDataJSON() as {
				selected?: string[];
				cancelled?: boolean;
			};
			answered = true;
			return reply({ data: { accepted: true }, meta: {} });
		}
		return route.continue();
	});

	await page.goto("/ui/");
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	const box = dock.getByTestId("agent-ask-user");
	await expect(box).toBeVisible();
	await expect(box).toContainText("开始生成前，请选择绘画风格");
	await expect(box.getByTestId("agent-ask-option-flat-vector")).toContainText(
		"极简扁平",
	);

	await box.getByTestId("agent-ask-option-ink-cinema").click();
	await expect.poll(() => answerBody?.selected).toEqual(["ink-cinema"]);
	expect(answerBody?.cancelled).toBe(false);
	await expect(box).toHaveCount(0);
});
