import { expect, test } from "@playwright/test";
import { agentRouteContext, initializeProjectStorage } from "./helpers";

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
				group: "group-a",
				preview_url: "/api/v1/styles/ink-cinema/frame",
			},
			{
				value: "flat-vector",
				label: "极简扁平",
				description: "留白、清晰边界和克制配色",
				group: "group-b",
				preview_url: null,
			},
		],
		multiple: false,
		allow_cancel: true,
		created_at: now,
	};
	let answered = false;
	let answerBody: { selected?: string[]; cancelled?: boolean } | null = null;

	await initializeProjectStorage(page, projectId, { collapseAgent: true });

	await page.route("**/api/v1/agent/**", async (route) => {
		const { url, method } = agentRouteContext(route);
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

test("ask_user keeps many options scrollable inside a narrow viewport", async ({
	page,
}) => {
	await page.setViewportSize({ width: 390, height: 640 });
	const projectResponse = await page.request.post("/api/v1/projects", {
		data: { name: `ASK-USER-MANY-${Date.now()}` },
	});
	expect(projectResponse.ok()).toBeTruthy();
	const projectId = (await projectResponse.json()).data.id as string;
	const now = Date.now();
	const session = {
		id: "00000000-0000-0000-0000-000000000012",
		project_id: projectId,
		title: "多选项",
		identity: "assistant",
		created_at: now,
		updated_at: now,
	};
	const ask = {
		id: "ask_many",
		session_id: session.id,
		project_id: projectId,
		kind: "general",
		question: "请选择一个方案",
		detail: "选项较多时应留在弹层内部滚动。",
		options: Array.from({ length: 14 }, (_, index) => ({
			value: `option-${index}`,
			label: `方案 ${index}`,
			description: "带说明文字的选项，用来验证窄屏不会把后续内容顶出屏幕。",
			group: `分组 ${index % 4}`,
			preview_url: null,
		})),
		multiple: false,
		allow_cancel: true,
		created_at: now,
	};

	await initializeProjectStorage(page, projectId, { collapseAgent: true });
	await page.route("**/api/v1/agent/**", async (route) => {
		const { url, method } = agentRouteContext(route);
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
			return reply({ data: [ask], meta: {} });
		}
		return route.continue();
	});

	await page.goto("/ui/");
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	const box = dock.getByTestId("agent-ask-user");
	await expect(box).toBeVisible();
	const boxBounds = await box.boundingBox();
	expect(boxBounds).not.toBeNull();
	expect(boxBounds!.y).toBeGreaterThanOrEqual(0);
	expect(boxBounds!.y + boxBounds!.height).toBeLessThanOrEqual(641);

	const options = box.getByTestId("agent-ask-options");
	const metrics = await options.evaluate((element) => ({
		clientHeight: element.clientHeight,
		scrollHeight: element.scrollHeight,
		overflowY: getComputedStyle(element).overflowY,
	}));
	expect(metrics.overflowY).toBe("auto");
	expect(metrics.scrollHeight).toBeGreaterThan(metrics.clientHeight);

	const last = box.getByTestId("agent-ask-option-option-13");
	const scrolled = await options.evaluate((element) => {
		element.scrollTop = element.scrollHeight;
		return element.scrollTop;
	});
	expect(scrolled).toBeGreaterThan(0);
	const lastBounds = await last.boundingBox();
	const optionsBounds = await options.boundingBox();
	expect(lastBounds).not.toBeNull();
	expect(optionsBounds).not.toBeNull();
	expect(lastBounds!.y + lastBounds!.height).toBeLessThanOrEqual(
		optionsBounds!.y + optionsBounds!.height + 1,
	);
});
