# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/agent-harness.spec.ts >> agent messages align by role and tool arguments fold at the second level
- Location: ui/tests/agent-harness.spec.ts:266:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  1   | import { expect, type Locator, test } from "@playwright/test";
  2   | 
  3   | import { createProject, uploadPngFile } from "./helpers";
  4   | 
  5   | async function ensureAgentProject(
  6   | 	page: import("@playwright/test").Page,
  7   | 	request: import("@playwright/test").APIRequestContext,
  8   | 	prefix: string,
  9   | ) {
> 10  | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  11  | 	await createProject(page, `${prefix}-${Date.now()}`);
  12  | 	const projectId = await page.getByTestId("project-select").inputValue();
  13  | 	expect(projectId).toBeTruthy();
  14  | 	return projectId;
  15  | }
  16  | 
  17  | async function createAgentSession(
  18  | 	request: import("@playwright/test").APIRequestContext,
  19  | 	projectId: string,
  20  | 	title?: string,
  21  | ) {
  22  | 	const response = await request.post("/api/v1/agent/sessions", {
  23  | 		data: { project_id: projectId, ...(title ? { title } : {}) },
  24  | 	});
  25  | 	expect(response.ok()).toBeTruthy();
  26  | 	return (await response.json()).data as {
  27  | 		id: string;
  28  | 		title: string;
  29  | 		identity: string;
  30  | 		project_id: string;
  31  | 		created_at: number;
  32  | 		updated_at: number;
  33  | 	};
  34  | }
  35  | 
  36  | async function agentSessions(
  37  | 	request: import("@playwright/test").APIRequestContext,
  38  | 	projectId: string,
  39  | ) {
  40  | 	const response = await request.get(
  41  | 		`/api/v1/agent/sessions?project_id=${projectId}&limit=50`,
  42  | 	);
  43  | 	expect(response.ok()).toBeTruthy();
  44  | 	return (await response.json()).data as Array<{ id: string; title: string }>;
  45  | }
  46  | 
  47  | async function selectAgentSession(
  48  | 	dock: Locator,
  49  | 	id: string,
  50  | ) {
  51  | 	await dock.getByRole("button", { name: "Agent 会话" }).click();
  52  | 	await dock.getByTestId(`agent-session-item-${id}`).click();
  53  | 	await expect(dock.getByTestId("agent-session-drawer")).toHaveCount(0);
  54  | }
  55  | 
  56  | const PNG_1X1 = Buffer.from(
  57  | 	"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Wl2nWQAAAAASUVORK5CYII=",
  58  | 	"base64",
  59  | );
  60  | 
  61  | test("agent run trace is a single-line summary that expands to steps", async ({
  62  | 	page,
  63  | 	request,
  64  | }) => {
  65  | 	const projectId = await ensureAgentProject(page, request, "AGENT-TRACE");
  66  | 	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
  67  | 	await dock.getByRole("button", { name: "新对话" }).click();
  68  | 	await expect
  69  | 		.poll(async () => {
  70  | 			const list = await agentSessions(request, projectId);
  71  | 			return list[0]?.id;
  72  | 		})
  73  | 		.toBeTruthy();
  74  | 	const sessions = await agentSessions(request, projectId);
  75  | 	const sessionId = sessions[0].id;
  76  | 
  77  | 	await page.evaluate((id) => {
  78  | 		const fire = (detail: Record<string, unknown>) => {
  79  | 			window.dispatchEvent(
  80  | 				new CustomEvent("sdw:agent-progress", {
  81  | 					detail: { kind: "agent_progress", session_id: id, ...detail },
  82  | 				}),
  83  | 			);
  84  | 		};
  85  | 		fire({ phase: "started" });
  86  | 		fire({ phase: "thinking", step: 1, round: 1 });
  87  | 		fire({
  88  | 			phase: "tool_started",
  89  | 			step: 2,
  90  | 			tool: "db_query",
  91  | 			arguments: { sql: "select 1" },
  92  | 		});
  93  | 		fire({ phase: "tool_finished", step: 2, tool: "db_query", ok: true, elapsed_ms: 120 });
  94  | 	}, sessionId);
  95  | 
  96  | 	const run = dock.locator(".agent-run");
  97  | 	await expect(run).toBeVisible();
  98  | 	await expect(run.locator(".agent-run-summary")).toContainText("正在");
  99  | 	await expect(run.locator(".agent-run-body")).toHaveCount(0);
  100 | 
  101 | 	await page.evaluate((id) => {
  102 | 		window.dispatchEvent(
  103 | 			new CustomEvent("sdw:agent-progress", {
  104 | 				detail: {
  105 | 					kind: "agent_progress",
  106 | 					session_id: id,
  107 | 					phase: "completed",
  108 | 					ok: true,
  109 | 					elapsed_ms: 500,
  110 | 				},
```