import { expect, test } from "@playwright/test";

test("right agent dock ships built-in switchable identities", async ({
	page,
}) => {
	await page.goto("/ui/");
	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
	await expect(dock).toBeVisible();

	const picker = dock.getByLabel("Agent 身份");
	await expect(picker).toBeVisible();
	await expect(picker.locator("option")).toHaveCount(5);
	await expect(picker).toHaveValue("assistant");

	await dock.getByRole("button", { name: "新对话" }).click();
	await expect(dock.getByText(/我是通用助手/)).toBeVisible();
	await expect(dock.getByText("可以直接说：")).toBeVisible();

	const patched = page.waitForResponse(
		(response) =>
			response.request().method() === "PATCH" &&
			response.url().includes("/api/v1/agent/sessions/"),
	);
	await picker.selectOption("screenwriter");
	const response = await patched;
	expect((await response.json()).data.identity).toBe("screenwriter");
	await expect(picker).toHaveValue("screenwriter");
	await expect(dock.getByText(/我是编剧/)).toBeVisible();

	await page.reload();
	await expect(
		page
			.getByRole("complementary", { name: "Agent 聊天栏" })
			.getByLabel("Agent 身份"),
	).toHaveValue("screenwriter");
});
