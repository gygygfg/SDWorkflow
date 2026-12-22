import { expect, type Locator, test } from "@playwright/test";

import { must } from "../src/shared/must";
import { createProject, uploadPngFile } from "./helpers";

async function ensureAgentProject(
	page: import("@playwright/test").Page,
	_request: import("@playwright/test").APIRequestContext,
	prefix: string,
) {
	await page.goto("/ui/");
	await createProject(page, `${prefix}-${Date.now()}`);
	const projectId = await page.getByTestId("project-select").inputValue();
	expect(projectId).toBeTruthy();
	return projectId;
}

async function createAgentSession(
	request: import("@playwright/test").APIRequestContext,
	projectId: string,
	title?: string,
) {
	const response = await request.post("/api/v1/agent/sessions", {
		data: { project_id: projectId, ...(title ? { title } : {}) },
	});
	expect(response.ok()).toBeTruthy();
	return (await response.json()).data as {
		id: string;
		title: string;
		identity: string;
		project_id: string;
		created_at: number;
		updated_at: number;
	};
}

async function agentSessions(
	request: import("@playwright/test").APIRequestContext,
	projectId: string,
) {
	const response = await request.get(
		`/api/v1/agent/sessions?project_id=${projectId}&limit=50`,
	);
	expect(response.ok()).toBeTruthy();
	return (await response.json()).data as Array<{ id: string; title: string }>;
}

async function selectAgentSession(dock: Locator, id: string) {
	await dock.getByRole("button", { name: "Agent 会话" }).click();
	await dock.getByTestId(`agent-session-item-${id}`).click();
	await expect(dock.getByTestId("agent-session-drawer")).toHaveCount(0);
}

const PNG_1X1 = Buffer.from(
	"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Wl2nWQAAAAASUVORK5CYII=",
	"base64",
);

test("agent run trace is a single-line summary that expands to steps", async ({
	page,
	request,
}) => {
	const projectId = await ensureAgentProject(page, request, "AGENT-TRACE");
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await dock.getByRole("button", { name: "新对话" }).click();
	await expect
		.poll(async () => {
			const list = await agentSessions(request, projectId);
			return list[0]?.id;
		})
		.toBeTruthy();
	const sessions = await agentSessions(request, projectId);
	const sessionId = sessions[0].id;

	await page.evaluate((id) => {
		const fire = (detail: Record<string, unknown>) => {
			window.dispatchEvent(
				new CustomEvent("sdw:agent-progress", {
					detail: { kind: "agent_progress", session_id: id, ...detail },
				}),
			);
		};
		fire({ phase: "started" });
		fire({ phase: "thinking", step: 1, round: 1 });
		fire({
			phase: "tool_started",
			step: 2,
			tool: "db_query",
			arguments: { sql: "select 1" },
		});
		fire({
			phase: "tool_finished",
			step: 2,
			tool: "db_query",
			ok: true,
			elapsed_ms: 120,
		});
	}, sessionId);

	const run = dock.locator(".agent-run");
	await expect(run).toBeVisible();
	await expect(run.locator(".agent-run-summary")).toContainText("正在");
	await expect(run.locator(".agent-run-body")).toHaveCount(0);

	await page.evaluate((id) => {
		window.dispatchEvent(
			new CustomEvent("sdw:agent-progress", {
				detail: {
					kind: "agent_progress",
					session_id: id,
					phase: "completed",
					ok: true,
					elapsed_ms: 500,
				},
			}),
		);
	}, sessionId);
	await expect(run.locator(".agent-run-summary")).toContainText(
		"已完成 · 2 步",
	);
	await run.locator(".agent-run-summary").click();
	await expect(run.locator(".agent-run-body")).toBeVisible();
	await expect(run.getByTestId("agent-run-thinking-toggle")).toHaveCount(0);
	await expect(run.getByTestId("agent-run-tools-toggle")).toHaveCount(0);
	await expect(run.getByTestId("agent-run-thinking-toggle-1")).toContainText(
		"第 1 轮",
	);
	await expect(run.getByTestId("agent-run-tool-toggle-2")).toContainText(
		"查询数据库",
	);
	await expect(run.getByTestId("agent-run-tool-args-2")).toBeHidden();
	await run.getByTestId("agent-run-thinking-toggle-1").click();
	await expect(run.locator(".agent-run-step-body")).toContainText(
		"本轮思考已完成",
	);
	await run.getByTestId("agent-run-tool-toggle-2").click();
	await expect(run.getByTestId("agent-run-tool-2")).toContainText("120ms");
	await expect(run.getByTestId("agent-run-tool-args-2")).toContainText(
		'"sql": "select 1"',
	);
});

test("agent run trace surfaces tool failure text", async ({
	page,
	request,
}) => {
	const projectId = await ensureAgentProject(page, request, "AGENT-FAIL");
	const session = await createAgentSession(request, projectId);
	await page.reload();
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await selectAgentSession(dock, session.id);

	await page.evaluate((id) => {
		const fire = (detail: Record<string, unknown>) => {
			window.dispatchEvent(
				new CustomEvent("sdw:agent-progress", {
					detail: { kind: "agent_progress", session_id: id, ...detail },
				}),
			);
		};
		fire({ phase: "started" });
		fire({ phase: "thinking", step: 1, round: 1 });
		fire({ phase: "tool_started", step: 2, tool: "db_query" });
		fire({
			phase: "tool_finished",
			step: 2,
			tool: "db_query",
			ok: false,
			elapsed_ms: 80,
			error: "查询失败: no such column",
		});
		fire({ phase: "completed", ok: true, elapsed_ms: 300 });
	}, session.id);

	const run = dock.locator(".agent-run");
	await expect(run).toHaveClass(/failed/);
	await expect(run.locator(".agent-run-summary")).toContainText("1 个工具失败");
	await expect(run.getByTestId("agent-run-tool-preview-2")).toHaveCount(0);
	await expect(run.locator(".agent-tool-call-error")).toBeHidden();
	await run.locator(".agent-run-summary").click();
	await expect(run.getByTestId("agent-run-tool-toggle-2")).toBeVisible();
	await expect(run.locator(".agent-tool-call-error")).toBeHidden();
	await run.getByTestId("agent-run-tool-toggle-2").click();
	await expect(run.locator(".agent-tool-call-error")).toContainText(
		"查询失败: no such column",
	);
});

test("persisted final answer replaces the completed live process card", async ({
	page,
	request,
}) => {
	const projectId = await ensureAgentProject(page, request, "AGENT-DEDUPE");
	const session = await createAgentSession(request, projectId);
	const now = Date.now();
	const messages = [
		{
			id: "msg-assistant",
			session_id: session.id,
			role: "assistant",
			content: "先查询数据库。",
			created_at: now,
			tool_calls: [
				{
					id: "call-1",
					name: "db_query",
					arguments: { sql: "select 1" },
				},
			],
			tool_call_id: null,
		},
		{
			id: "msg-tool",
			session_id: session.id,
			role: "tool",
			content: JSON.stringify({ error: "查询失败" }),
			created_at: now + 1,
			tool_calls: [],
			tool_call_id: "call-1",
		},
		{
			id: "msg-final",
			session_id: session.id,
			role: "assistant",
			content: "已处理错误。",
			created_at: now + 60_000,
			tool_calls: [],
			tool_call_id: null,
		},
	];
	await page.route(
		new RegExp(`/api/v1/agent/sessions/${session.id}$`),
		async (route) => {
			if (route.request().method() !== "GET") {
				await route.continue();
				return;
			}
			await route.fulfill({
				contentType: "application/json",
				body: JSON.stringify({
					data: {
						session: {
							...session,
							created_at: now,
							updated_at: now + 2,
						},
						messages,
					},
					meta: { request_id: "req-e2e-agent-dedupe" },
				}),
			});
		},
	);

	await page.reload();
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await selectAgentSession(dock, session.id);
	await expect(dock.locator(".agent-message.assistant")).toContainText(
		"已处理错误。",
	);

	await page.evaluate((id) => {
		const fire = (detail: Record<string, unknown>) => {
			window.dispatchEvent(
				new CustomEvent("sdw:agent-progress", {
					detail: { kind: "agent_progress", session_id: id, ...detail },
				}),
			);
		};
		fire({ phase: "started" });
		fire({ phase: "thinking", step: 1, round: 1 });
		fire({ phase: "completed", ok: true, elapsed_ms: 300 });
	}, session.id);

	await expect(dock.locator(".agent-process")).toHaveCount(1);
	await expect(dock.locator(".agent-run")).toHaveCount(0);
});

test("agent messages align by role and tool arguments fold at the second level", async ({
	page,
	request,
}) => {
	const projectId = await ensureAgentProject(page, request, "AGENT-FOLD");
	const session = await createAgentSession(request, projectId);
	const now = Date.now();
	const error = "模型配置失败: timeout_secs 必须是 1 到 3600 的整数";
	const messages = [
		{
			id: "msg-user",
			session_id: session.id,
			role: "user",
			content: "帮我调整模型配置",
			created_at: now,
			tool_calls: [],
			tool_call_id: null,
		},
		{
			id: "msg-assistant",
			session_id: session.id,
			role: "assistant",
			content: "先调整模型路由配置。",
			created_at: now + 1,
			tool_calls: [
				{
					id: "call-1",
					name: "model_config_set",
					arguments: {
						role: "text",
						model: "doubao",
						timeout_secs: 99999,
					},
				},
			],
			tool_call_id: null,
		},
		{
			id: "msg-tool",
			session_id: session.id,
			role: "tool",
			content: JSON.stringify({ error }),
			created_at: now + 2,
			tool_calls: [],
			tool_call_id: "call-1",
		},
		{
			id: "msg-assistant-2",
			session_id: session.id,
			role: "assistant",
			content: "再确认一次数据库状态。",
			created_at: now + 3,
			tool_calls: [
				{
					id: "call-2",
					name: "db_query",
					arguments: { sql: "select 2" },
				},
			],
			tool_call_id: null,
		},
		{
			id: "msg-tool-2",
			session_id: session.id,
			role: "tool",
			content: JSON.stringify({ rows: [1] }),
			created_at: now + 4,
			tool_calls: [],
			tool_call_id: "call-2",
		},
		{
			id: "msg-final",
			session_id: session.id,
			role: "assistant",
			content: "已收到错误。",
			created_at: now + 5,
			tool_calls: [],
			tool_call_id: null,
		},
	];

	await page.route(
		new RegExp(`/api/v1/agent/sessions/${session.id}$`),
		async (route) => {
			if (route.request().method() !== "GET") {
				await route.continue();
				return;
			}
			await route.fulfill({
				contentType: "application/json",
				body: JSON.stringify({
					data: {
						session: {
							...session,
							created_at: now,
							updated_at: now + 2,
						},
						messages,
					},
					meta: { request_id: "req-e2e-agent-fold" },
				}),
			});
		},
	);

	await page.reload();
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await selectAgentSession(dock, session.id);

	const list = dock.locator(".agent-messages");
	const userCard = list.locator(".agent-message.user");
	const assistantCard = list.locator(".agent-message.assistant");
	const process = list.locator(".agent-process");
	await expect(userCard).toContainText("帮我调整模型配置");
	await expect(assistantCard).toContainText("已收到错误。");
	await expect(process).toBeVisible();

	const listBox = await list.boundingBox();
	const userBox = await userCard.boundingBox();
	const assistantBox = await assistantCard.boundingBox();
	const processBox = await process.boundingBox();
	expect(listBox).not.toBeNull();
	expect(userBox).not.toBeNull();
	expect(assistantBox).not.toBeNull();
	expect(processBox).not.toBeNull();
	expect(must(userBox).x + must(userBox).width).toBeGreaterThan(
		must(listBox).x + must(listBox).width - 18,
	);
	expect(must(assistantBox).x).toBeLessThan(must(listBox).x + 18);
	expect(must(processBox).x).toBeLessThan(must(listBox).x + 18);

	await expect(dock.locator(".agent-process-error-preview")).toHaveCount(0);
	await expect(dock.locator(".agent-tool-call-error")).toBeHidden();
	await expect(dock.getByTestId("tool-args-call-1")).toBeHidden();

	const processToggle = dock.getByTestId("agent-process-toggle-msg-assistant");
	await expect(processToggle).toContainText("2 轮思考");
	await expect(processToggle).toContainText("2 次工具调用");
	await expect(processToggle).toContainText("1 个失败");
	await processToggle.click();
	await expect(
		dock.getByTestId("agent-thinking-toggle-msg-assistant"),
	).toBeVisible();
	await expect(
		dock.getByTestId("agent-tools-toggle-msg-assistant"),
	).toHaveCount(0);
	await expect(dock.getByTestId("tool-toggle-call-1")).toBeVisible();

	// 思考和工具调用严格按上下文顺序排列，不再拆成两个分组。
	const sequence = process.locator(".agent-process-sequence-item");
	await expect(sequence).toHaveCount(4);
	const sequenceTexts = await sequence.allTextContents();
	expect(sequenceTexts[0]).toContain("第 1 轮");
	expect(sequenceTexts[1]).toContain("修改模型配置");
	expect(sequenceTexts[2]).toContain("第 2 轮");
	expect(sequenceTexts[3]).toContain("查询数据库");

	await expect(dock.locator(".agent-tool-call-error")).toBeHidden();
	await dock.getByTestId("agent-thinking-toggle-msg-assistant").click();
	await expect(
		dock
			.getByTestId("agent-thinking-msg-assistant")
			.locator(".agent-thinking-content"),
	).toContainText("先调整模型路由配置。");
	await dock.getByTestId("tool-toggle-call-1").click();
	await expect(dock.locator(".agent-tool-call-error")).toContainText(error);
	await expect(dock.locator(".agent-process-error-preview")).toHaveCount(0);
	await expect(process.locator("button")).toHaveCount(1);
	const args = dock.getByTestId("tool-args-call-1");
	await expect(args).toContainText('"timeout_secs"');
	expect(await args.evaluate((node) => getComputedStyle(node).userSelect)).toBe(
		"text",
	);
	const selection = await args.evaluate((node) => {
		const range = document.createRange();
		range.selectNodeContents(node);
		const current = window.getSelection();
		current?.removeAllRanges();
		current?.addRange(range);
		return current?.toString() ?? "";
	});
	expect(selection).toContain('"timeout_secs"');
	const contextMenuAllowed = await args.evaluate((node) =>
		node.dispatchEvent(
			new MouseEvent("contextmenu", {
				bubbles: true,
				cancelable: true,
				button: 2,
			}),
		),
	);
	expect(contextMenuAllowed).toBe(true);

	const userText = userCard.locator(".agent-content");
	expect(
		await userText.evaluate((node) => getComputedStyle(node).userSelect),
	).toBe("text");
	const messageSelection = await userText.evaluate((node) => {
		const range = document.createRange();
		range.selectNodeContents(node);
		const current = window.getSelection();
		current?.removeAllRanges();
		current?.addRange(range);
		return current?.toString() ?? "";
	});
	expect(messageSelection).toContain("帮我调整模型配置");
	expect(
		await userText.evaluate((node) =>
			node.dispatchEvent(
				new MouseEvent("contextmenu", {
					bubbles: true,
					cancelable: true,
					button: 2,
				}),
			),
		),
	).toBe(false);
});

test("agent messages render markdown and the process block copies on right click", async ({
	page,
	request,
}) => {
	await page.addInitScript(() => {
		Object.defineProperty(navigator, "clipboard", {
			configurable: true,
			value: {
				writeText: async (value: string) => {
					(window as Window & { __sdwCopied?: string }).__sdwCopied = value;
				},
			},
		});
	});
	const projectId = await ensureAgentProject(page, request, "AGENT-MARKDOWN");
	const session = await createAgentSession(request, projectId);
	const now = Date.now();
	await page.route(
		new RegExp(`/api/v1/agent/sessions/${session.id}$`),
		async (route) => {
			if (route.request().method() !== "GET") {
				await route.continue();
				return;
			}
			await route.fulfill({
				contentType: "application/json",
				body: JSON.stringify({
					data: {
						session: {
							...session,
							created_at: now,
							updated_at: now + 3,
						},
						messages: [
							{
								id: "md-user",
								session_id: session.id,
								role: "user",
								content: "检查当前素材",
								created_at: now,
								tool_calls: [],
								tool_call_id: null,
							},
							{
								id: "md-process",
								session_id: session.id,
								role: "assistant",
								content: "先查询当前工程记录。",
								created_at: now + 1,
								tool_calls: [
									{
										id: "md-call",
										name: "db_query",
										arguments: { sql: "select count(*) from asset" },
									},
								],
								tool_call_id: null,
							},
							{
								id: "md-tool",
								session_id: session.id,
								role: "tool",
								content: JSON.stringify({ rows: [{ count: 2 }] }),
								created_at: now + 2,
								tool_calls: [],
								tool_call_id: "md-call",
							},
							{
								id: "md-final",
								session_id: session.id,
								role: "assistant",
								content:
									'## 完成\n\n**重点**：共 2 条素材。\n\n- 第一条\n- 第二条\n\n```json\n{"ok":true}\n```',
								created_at: now + 3,
								tool_calls: [],
								tool_call_id: null,
							},
						],
					},
					meta: { request_id: "req-e2e-agent-markdown" },
				}),
			});
		},
	);

	await page.reload();
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await selectAgentSession(dock, session.id);
	const answer = dock.locator(".agent-message.assistant").last();
	await expect(answer.locator(".agent-markdown h2")).toHaveText("完成");
	await expect(answer.locator(".agent-markdown strong")).toHaveText("重点");
	await expect(answer.locator(".agent-markdown li")).toHaveCount(2);
	await expect(answer.locator(".agent-markdown pre code")).toContainText(
		'"ok":true',
	);

	const process = dock.locator(".agent-process");
	await process.locator(".agent-process-summary").click({ button: "right" });
	await expect
		.poll(() =>
			page.evaluate(
				() => (window as Window & { __sdwCopied?: string }).__sdwCopied ?? "",
			),
		)
		.toContain("Agent 过程");
	const copied = await page.evaluate(
		() => (window as Window & { __sdwCopied?: string }).__sdwCopied ?? "",
	);
	expect(copied).toContain("思考 · 第 1 轮");
	expect(copied).toContain("工具 · 查询数据库");
	expect(copied).toContain('"sql": "select count(*) from asset"');
	expect(copied).toContain('"count": 2');
});

test("sending a message renders the user bubble before the model responds", async ({
	page,
	request,
}) => {
	const projectId = await ensureAgentProject(page, request, "AGENT-OPTIMISTIC");
	const session = await createAgentSession(request, projectId);
	let releaseReply: (() => void) | null = null;
	const replyGate = new Promise<void>((resolve) => {
		releaseReply = resolve;
	});
	let sawPost = false;

	await page.route(
		new RegExp(`/api/v1/agent/sessions/${session.id}/messages$`),
		async (route) => {
			if (route.request().method() !== "POST") {
				await route.continue();
				return;
			}
			sawPost = true;
			await replyGate;
			await route.fulfill({
				contentType: "application/json",
				body: JSON.stringify({
					data: { session, messages: [] },
					meta: { request_id: "req-e2e-agent-optimistic" },
				}),
			});
		},
	);

	await page.reload();
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await selectAgentSession(dock, session.id);

	try {
		const input = dock.locator("textarea");
		await input.fill("请立即显示这条用户消息");
		await dock.getByRole("button", { name: "发送" }).click();
		await expect.poll(() => sawPost).toBe(true);

		const optimistic = dock
			.locator(".agent-message.user")
			.filter({ hasText: "请立即显示这条用户消息" });
		await expect(optimistic).toBeVisible({ timeout: 1_000 });
		const listBox = await dock.locator(".agent-messages").boundingBox();
		const messageBox = await optimistic.boundingBox();
		expect(listBox).not.toBeNull();
		expect(messageBox).not.toBeNull();
		expect(must(messageBox).x + must(messageBox).width).toBeGreaterThan(
			must(listBox).x + must(listBox).width - 18,
		);
	} finally {
		releaseReply?.();
	}
});

test("dragging an asset into the agent composer inserts a reference", async ({
	page,
}) => {
	await page.goto("/ui/");
	await createProject(page, `AGENT-DRAG-${Date.now()}`);
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await dock.getByRole("button", { name: "新对话" }).click();
	await expect(dock.locator("textarea")).toBeEnabled();
	await uploadPngFile(page, "drag-to-agent.png", PNG_1X1);

	const source = page.getByTestId("pool-item").first();
	const target = page.locator("aside.agent-dock textarea");
	await expect(source).toBeVisible();
	const assetName = (await source.locator(".asset-path").textContent())?.trim();
	expect(assetName).toBeTruthy();

	const dataTransfer = await page.evaluateHandle(() => new DataTransfer());
	await source.dispatchEvent("dragstart", { dataTransfer });
	await target.dispatchEvent("dragover", { dataTransfer });
	await target.dispatchEvent("drop", { dataTransfer });

	await expect(target).toHaveValue(
		new RegExp(
			`\\[素材: ${(assetName ?? "").replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} \\([^)]+\\)\\]`,
		),
	);
});

test("agent messages auto-scroll to the latest message", async ({
	page,
	request,
}) => {
	const projectId = await ensureAgentProject(page, request, "AGENT-SCROLL");
	const session = await createAgentSession(request, projectId);
	const messages = Array.from({ length: 40 }, (_, index) => ({
		id: `seed-${index}`,
		session_id: session.id,
		role: index % 2 === 0 ? "user" : "assistant",
		content: `自动滚动测试消息 ${index}：${"内容".repeat(24)}`,
		created_at: Date.now(),
		tool_calls: [],
	}));

	await page.route(/\/api\/v1\/agent\/sessions\/[^/?]+$/, async (route) => {
		if (route.request().method() !== "GET") {
			await route.continue();
			return;
		}
		await route.fulfill({
			contentType: "application/json",
			body: JSON.stringify({
				data: {
					session: {
						...session,
						created_at: Date.now(),
						updated_at: Date.now(),
					},
					messages,
				},
				meta: { request_id: "req-e2e-scroll" },
			}),
		});
	});

	await page.reload();
	const container = page.locator(".agent-messages");
	await expect(container).toBeVisible();
	await expect(container.locator(".agent-message")).toHaveCount(40);
	await expect
		.poll(async () =>
			container.evaluate(
				(element) =>
					element.scrollHeight - element.scrollTop - element.clientHeight,
			),
		)
		.toBeLessThanOrEqual(24);
});

test("agent session list mounts only when opened and supports deletion", async ({
	page,
	request,
}) => {
	const projectId = await ensureAgentProject(page, request, "AGENT-SESSIONS");
	const session = await createAgentSession(request, projectId);

	await page.reload();
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await expect(dock.getByTestId("agent-session-drawer")).toHaveCount(0);
	await expect(dock.getByTestId("agent-session-list")).toHaveCount(0);

	await dock.getByRole("button", { name: "Agent 会话" }).click();
	await expect(dock.getByTestId("agent-session-drawer")).toBeVisible();
	await dock.getByTestId(`agent-session-item-${session.id}`).click();
	await expect(dock.getByTestId("agent-session-drawer")).toHaveCount(0);

	await dock.getByRole("button", { name: "Agent 会话" }).click();
	await dock.getByTestId(`agent-session-delete-${session.id}`).click();
	await expect(
		dock.getByTestId(`agent-session-item-${session.id}`),
	).toHaveCount(0);
	await expect
		.poll(async () =>
			(await request.get(`/api/v1/agent/sessions/${session.id}`)).status(),
		)
		.toBe(404);
});

test("agent composer overlays send button without letting text run beneath it", async ({
	page,
	request,
}) => {
	const projectId = await ensureAgentProject(page, request, "AGENT-COMPOSER");
	const session = await createAgentSession(request, projectId);

	await page.reload();
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await selectAgentSession(dock, session.id);
	const composer = dock.locator(".agent-composer");
	const textarea = composer.locator("textarea");
	const send = composer.getByRole("button", { name: "发送" });
	const [composerBox, textareaBox, buttonBox] = await Promise.all([
		composer.boundingBox(),
		textarea.boundingBox(),
		send.boundingBox(),
	]);
	expect(composerBox).not.toBeNull();
	expect(textareaBox).not.toBeNull();
	expect(buttonBox).not.toBeNull();
	expect(must(buttonBox).x).toBeGreaterThanOrEqual(must(composerBox).x);
	expect(must(buttonBox).y).toBeGreaterThanOrEqual(must(composerBox).y);
	expect(must(buttonBox).x + must(buttonBox).width).toBeLessThanOrEqual(
		must(textareaBox).x + must(textareaBox).width + 1,
	);
	expect(must(buttonBox).y + must(buttonBox).height).toBeLessThanOrEqual(
		must(textareaBox).y + must(textareaBox).height + 1,
	);
	const paddingBottom = await textarea.evaluate((element) =>
		Number.parseFloat(getComputedStyle(element).paddingBottom),
	);
	expect(paddingBottom).toBeGreaterThanOrEqual(must(buttonBox).height + 6);
});

test("agent composer sends on Ctrl+Space and keeps Enter as a newline", async ({
	page,
	request,
}) => {
	const projectId = await ensureAgentProject(
		page,
		request,
		"AGENT-COMPOSER-KEY",
	);
	const session = await createAgentSession(request, projectId);
	const sent: Array<{ content: string }> = [];

	await page.route(
		new RegExp(`/api/v1/agent/sessions/${session.id}/messages$`),
		async (route) => {
			if (route.request().method() !== "POST") {
				await route.continue();
				return;
			}
			sent.push(route.request().postDataJSON() as { content: string });
			await route.fulfill({
				status: 200,
				contentType: "application/json",
				body: JSON.stringify({
					data: { session, messages: [] },
					meta: { request_id: "req-e2e-agent-composer-key" },
				}),
			});
		},
	);

	await page.reload();
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await selectAgentSession(dock, session.id);
	const input = dock.locator("textarea");

	await expect(input).toHaveAttribute("wrap", "soft");
	const wrapping = await input.evaluate((element) => {
		const style = getComputedStyle(element);
		return {
			whiteSpace: style.whiteSpace,
			overflowWrap: style.overflowWrap,
			wordBreak: style.wordBreak,
		};
	});
	expect(wrapping.whiteSpace).toBe("pre-wrap");
	expect(wrapping.overflowWrap).toBe("anywhere");
	expect(wrapping.wordBreak).toBe("break-word");

	await input.fill("第一行");
	await input.press("Enter");
	await expect(input).toHaveValue("第一行\n");
	await input.type("第二行");
	expect(sent).toHaveLength(0);

	await input.press("Control+Space");
	await expect.poll(() => sent.length).toBe(1);
	expect(sent[0].content).toBe("第一行\n第二行");
	await expect(input).toHaveValue("");
});

test("collapsed agent rail fills the full dock height", async ({ page }) => {
	await page.goto("/ui/");
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await dock.getByRole("button", { name: "收起 Agent" }).click();
	const collapsed = page.locator(".agent-dock.collapsed");
	const rail = collapsed.getByRole("button", { name: "展开 Agent" });
	const dockBox = await collapsed.boundingBox();
	const railBox = await rail.boundingBox();
	expect(dockBox).not.toBeNull();
	expect(railBox).not.toBeNull();
	expect(must(railBox).height).toBeGreaterThanOrEqual(must(dockBox).height - 2);
	await rail.click();
	await expect(page.locator(".agent-dock.collapsed")).toHaveCount(0);
});
