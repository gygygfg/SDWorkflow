import { expect, test } from "@playwright/test";

import { createProject } from "./helpers";

test("right agent dock uses fixed assistant identity without a switch", async ({
	page,
}) => {
	await page.goto("/ui/");
	await createProject(page, `IDENTITY-${Date.now()}`);
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await expect(dock).toBeVisible();
	await expect(dock.getByLabel("Agent 身份")).toHaveCount(0);

	await dock.getByRole("button", { name: "新对话" }).click();
	await expect(dock.getByText(/我是当前工作空间的助手/)).toBeVisible();
	await expect(dock.getByText("可以直接说：")).toBeVisible();

	const projectId = await page.getByTestId("project-select").inputValue();
	const response = await page.request.post("/api/v1/agent/sessions", {
		data: { project_id: projectId, identity: "screenwriter" },
	});
	expect(response.ok()).toBeTruthy();
	expect((await response.json()).data.identity).toBe("assistant");
});
