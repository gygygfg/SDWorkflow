# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/text-selection.spec.ts >> chrome labels stay unselectable while editable and copyable fields allow selection
- Location: ui/tests/text-selection.spec.ts:5:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  1  | import { expect, type Locator, test } from "@playwright/test";
  2  | 
  3  | import { createProject } from "./helpers";
  4  | 
  5  | test("chrome labels stay unselectable while editable and copyable fields allow selection", async ({
  6  | 	page,
  7  | }) => {
> 8  | 	await page.goto("/ui/");
     |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  9  | 	const status = page.locator(".statusbar");
  10 | 	const tab = page.locator(".view-tab").first();
  11 | 	const agentTitle = page.locator(".agent-dock-title");
  12 | 	const input = page.locator("aside.agent-dock textarea");
  13 | 	expect(
  14 | 		await status.evaluate((node) => getComputedStyle(node).userSelect),
  15 | 	).toBe("none");
  16 | 	expect(
  17 | 		await tab.evaluate((node) => getComputedStyle(node).userSelect),
  18 | 	).toBe("none");
  19 | 	expect(
  20 | 		await agentTitle.evaluate((node) => getComputedStyle(node).userSelect),
  21 | 	).toBe("none");
  22 | 	expect(
  23 | 		await input.evaluate((node) => getComputedStyle(node).userSelect),
  24 | 	).toBe("text");
  25 | });
  26 | 
  27 | async function expectSelectableWithCopyMenu(locator: Locator) {
  28 | 	await expect(locator).toBeVisible();
  29 | 	const expected = ((await locator.innerText()) || "").replace(/\s+/g, " ").trim();
  30 | 	expect(expected).not.toBe("");
  31 | 	expect(await locator.evaluate((node) => getComputedStyle(node).userSelect)).toBe("text");
  32 | 
  33 | 	const selected = await locator.evaluate((node) => {
  34 | 		const range = document.createRange();
  35 | 		range.selectNodeContents(node);
  36 | 		const current = window.getSelection();
  37 | 		current?.removeAllRanges();
  38 | 		current?.addRange(range);
  39 | 		return current?.toString() ?? "";
  40 | 	});
  41 | 	expect(selected.replace(/\s+/g, " ").trim()).toContain(expected.slice(0, 24));
  42 | 
  43 | 	const contextMenuAllowed = await locator.evaluate((node) =>
  44 | 		node.dispatchEvent(
  45 | 			new MouseEvent("contextmenu", {
  46 | 				bubbles: true,
  47 | 				cancelable: true,
  48 | 				button: 2,
  49 | 			}),
  50 | 		),
  51 | 	);
  52 | 	expect(contextMenuAllowed).toBe(true);
  53 | }
  54 | 
  55 | test("diagnostics, log upload and workflow parameters stay selectable", async ({
  56 | 	page,
  57 | }) => {
  58 | 	await page.goto("/ui/");
  59 | 	await page.getByTestId("tab-config").click();
  60 | 	await page.getByTestId("config-cat-diagnostics").click();
  61 | 
  62 | 	const diagnostics = page.locator(".diagnostics-panel");
  63 | 	await expect(diagnostics).toBeVisible();
  64 | 	await expectSelectableWithCopyMenu(
  65 | 		diagnostics
  66 | 			.locator(".diagnostics-list li")
  67 | 			.filter({ hasText: "日志" })
  68 | 			.locator(".version-value")
  69 | 			.first(),
  70 | 	);
  71 | 	await expectSelectableWithCopyMenu(
  72 | 		diagnostics.locator(".log-upload-settings p").first(),
  73 | 	);
  74 | 
  75 | 	await createProject(page, `TEXT-COPY-${Date.now()}`);
  76 | 	await page.getByTestId("tab-config").click();
  77 | 	await page.getByTestId("config-cat-workflows").click();
  78 | 	await page.getByRole("button", { name: "工程", exact: true }).click();
  79 | 	await page.getByLabel("工作流名称").fill(`参数可复制-${Date.now()}`);
  80 | 	await page.getByRole("button", { name: "新建工程工作流" }).click();
  81 | 	await expect(page.getByText("1 个节点", { exact: true })).toBeVisible();
  82 | 
  83 | 	const details = page.locator(".workflow-node-details").first();
  84 | 	await expectSelectableWithCopyMenu(details);
  85 | 	await expectSelectableWithCopyMenu(details.locator("dd").first());
  86 | 	await expectSelectableWithCopyMenu(details.locator("code").first());
  87 | });
  88 | 
```