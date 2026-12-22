# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/agent-identities.spec.ts >> right agent dock uses fixed assistant identity without a switch
- Location: ui/tests/agent-identities.spec.ts:5:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  1  | import { expect, test } from "@playwright/test";
  2  | 
  3  | import { createProject } from "./helpers";
  4  | 
  5  | test("right agent dock uses fixed assistant identity without a switch", async ({
  6  | 	page,
  7  | }) => {
> 8  | 	await page.goto("/ui/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  9  | 	await createProject(page, `IDENTITY-${Date.now()}`);
  10 | 	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
  11 | 	await expect(dock).toBeVisible();
  12 | 	await expect(dock.getByLabel("Agent 身份")).toHaveCount(0);
  13 | 
  14 | 	await dock.getByRole("button", { name: "新对话" }).click();
  15 | 	await expect(dock.getByText(/我是当前工程的助手/)).toBeVisible();
  16 | 	await expect(dock.getByText("可以直接说：")).toBeVisible();
  17 | 
  18 | 	const projectId = await page.getByTestId("project-select").inputValue();
  19 | 	const response = await page.request.post("/api/v1/agent/sessions", {
  20 | 		data: { project_id: projectId, identity: "screenwriter" },
  21 | 	});
  22 | 	expect(response.ok()).toBeTruthy();
  23 | 	expect((await response.json()).data.identity).toBe("assistant");
  24 | });
  25 | 
```