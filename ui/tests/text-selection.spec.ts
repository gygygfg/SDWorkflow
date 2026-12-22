import { expect, type Locator, test } from "@playwright/test";

import { createProject, openProjectWorkflow, selectAllText } from "./helpers";

test("chrome labels stay unselectable while editable and copyable fields allow selection", async ({
	page,
}) => {
	await page.goto("/ui/");
	const status = page.locator(".statusbar");
	const tab = page.locator(".view-tab").first();
	const agentTitle = page.locator(".agent-dock-title");
	const input = page.locator("aside.agent-dock textarea");
	expect(
		await status.evaluate((node) => getComputedStyle(node).userSelect),
	).toBe("none");
	expect(await tab.evaluate((node) => getComputedStyle(node).userSelect)).toBe(
		"none",
	);
	expect(
		await agentTitle.evaluate((node) => getComputedStyle(node).userSelect),
	).toBe("none");
	expect(
		await input.evaluate((node) => getComputedStyle(node).userSelect),
	).toBe("text");
});

async function expectSelectableWithCopyMenu(locator: Locator) {
	await expect(locator).toBeVisible();
	const expected = ((await locator.textContent()) || "").replace(/\s+/g, "");
	expect(expected).not.toBe("");
	expect(
		await locator.evaluate((node) => getComputedStyle(node).userSelect),
	).toBe("text");

	const selected = await selectAllText(locator);
	expect(selected.replace(/\s+/g, "")).toContain(expected.slice(0, 24));

	const contextMenuAllowed = await locator.evaluate((node) =>
		node.dispatchEvent(
			new MouseEvent("contextmenu", {
				bubbles: true,
				cancelable: true,
				button: 2,
			}),
		),
	);
	expect(contextMenuAllowed).toBe(true);
}

test("diagnostics, log upload and workflow parameters stay selectable", async ({
	page,
}) => {
	await page.goto("/ui/");
	await page.getByTestId("tab-config").click();
	await page.getByTestId("config-cat-diagnostics").click();

	const diagnostics = page.locator(".diagnostics-panel");
	await expect(diagnostics).toBeVisible();
	await expectSelectableWithCopyMenu(
		diagnostics
			.locator(".diagnostics-list li")
			.filter({ hasText: "日志" })
			.locator(".version-value")
			.first(),
	);
	await expectSelectableWithCopyMenu(
		diagnostics.locator(".log-upload-settings p").first(),
	);

	await createProject(page, `TEXT-COPY-${Date.now()}`);
	await openProjectWorkflow(page, `参数可复制-${Date.now()}`);
	await expect(page.getByText("1 个节点", { exact: true })).toBeVisible();

	const details = page.locator(".workflow-node-details").first();
	await expectSelectableWithCopyMenu(details);
	await expectSelectableWithCopyMenu(details.locator("dd").first());
	await expectSelectableWithCopyMenu(details.locator("code").first());
});
