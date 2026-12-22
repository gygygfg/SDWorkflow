# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/agent-harness.spec.ts >> collapsed agent rail fills the full dock height
- Location: ui/tests/agent-harness.spec.ts:676:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  577 | 
  578 | 	await page.route(
  579 | 		/\/api\/v1\/agent\/sessions\/[^/?]+$/,
  580 | 		async (route) => {
  581 | 			if (route.request().method() !== "GET") {
  582 | 				await route.continue();
  583 | 				return;
  584 | 			}
  585 | 			await route.fulfill({
  586 | 				contentType: "application/json",
  587 | 				body: JSON.stringify({
  588 | 					data: {
  589 | 						session: {
  590 | 							...session,
  591 | 							created_at: Date.now(),
  592 | 							updated_at: Date.now(),
  593 | 						},
  594 | 						messages,
  595 | 					},
  596 | 					meta: { request_id: "req-e2e-scroll" },
  597 | 				}),
  598 | 			});
  599 | 		},
  600 | 	);
  601 | 
  602 | 	await page.reload();
  603 | 	const container = page.locator(".agent-messages");
  604 | 	await expect(container).toBeVisible();
  605 | 	await expect(container.locator(".agent-message")).toHaveCount(40);
  606 | 	await expect
  607 | 		.poll(async () =>
  608 | 			container.evaluate(
  609 | 				(element) =>
  610 | 					element.scrollHeight - element.scrollTop - element.clientHeight,
  611 | 			),
  612 | 		)
  613 | 		.toBeLessThanOrEqual(24);
  614 | });
  615 | 
  616 | test("agent session list mounts only when opened and supports deletion", async ({
  617 | 	page,
  618 | 	request,
  619 | }) => {
  620 | 	const projectId = await ensureAgentProject(page, request, "AGENT-SESSIONS");
  621 | 	const session = await createAgentSession(request, projectId);
  622 | 
  623 | 	await page.reload();
  624 | 	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
  625 | 	await expect(dock.getByTestId("agent-session-drawer")).toHaveCount(0);
  626 | 	await expect(dock.getByTestId("agent-session-list")).toHaveCount(0);
  627 | 
  628 | 	await dock.getByRole("button", { name: "Agent 会话" }).click();
  629 | 	await expect(dock.getByTestId("agent-session-drawer")).toBeVisible();
  630 | 	await dock.getByTestId(`agent-session-item-${session.id}`).click();
  631 | 	await expect(dock.getByTestId("agent-session-drawer")).toHaveCount(0);
  632 | 
  633 | 	await dock.getByRole("button", { name: "Agent 会话" }).click();
  634 | 	await dock.getByTestId(`agent-session-delete-${session.id}`).click();
  635 | 	await expect(dock.getByTestId(`agent-session-item-${session.id}`)).toHaveCount(0);
  636 | 	await expect
  637 | 		.poll(async () => (await request.get(`/api/v1/agent/sessions/${session.id}`)).status())
  638 | 		.toBe(404);
  639 | });
  640 | 
  641 | test("agent composer overlays send button without letting text run beneath it", async ({
  642 | 	page,
  643 | 	request,
  644 | }) => {
  645 | 	const projectId = await ensureAgentProject(page, request, "AGENT-COMPOSER");
  646 | 	const session = await createAgentSession(request, projectId);
  647 | 
  648 | 	await page.reload();
  649 | 	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
  650 | 	await selectAgentSession(dock, session.id);
  651 | 	const composer = dock.locator(".agent-composer");
  652 | 	const textarea = composer.locator("textarea");
  653 | 	const send = composer.getByRole("button", { name: "发送" });
  654 | 	const [composerBox, textareaBox, buttonBox] = await Promise.all([
  655 | 		composer.boundingBox(),
  656 | 		textarea.boundingBox(),
  657 | 		send.boundingBox(),
  658 | 	]);
  659 | 	expect(composerBox).not.toBeNull();
  660 | 	expect(textareaBox).not.toBeNull();
  661 | 	expect(buttonBox).not.toBeNull();
  662 | 	expect(buttonBox!.x).toBeGreaterThanOrEqual(composerBox!.x);
  663 | 	expect(buttonBox!.y).toBeGreaterThanOrEqual(composerBox!.y);
  664 | 	expect(buttonBox!.x + buttonBox!.width).toBeLessThanOrEqual(
  665 | 		textareaBox!.x + textareaBox!.width + 1,
  666 | 	);
  667 | 	expect(buttonBox!.y + buttonBox!.height).toBeLessThanOrEqual(
  668 | 		textareaBox!.y + textareaBox!.height + 1,
  669 | 	);
  670 | 	const paddingBottom = await textarea.evaluate((element) =>
  671 | 		Number.parseFloat(getComputedStyle(element).paddingBottom),
  672 | 	);
  673 | 	expect(paddingBottom).toBeGreaterThanOrEqual(buttonBox!.height + 6);
  674 | });
  675 | 
  676 | test("collapsed agent rail fills the full dock height", async ({ page }) => {
> 677 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  678 | 	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
  679 | 	await dock.getByRole("button", { name: "收起 Agent" }).click();
  680 | 	const collapsed = page.locator(".agent-dock.collapsed");
  681 | 	const rail = collapsed.getByRole("button", { name: "展开 Agent" });
  682 | 	const dockBox = await collapsed.boundingBox();
  683 | 	const railBox = await rail.boundingBox();
  684 | 	expect(dockBox).not.toBeNull();
  685 | 	expect(railBox).not.toBeNull();
  686 | 	expect(railBox!.height).toBeGreaterThanOrEqual(dockBox!.height - 2);
  687 | 	await rail.click();
  688 | 	await expect(page.locator(".agent-dock.collapsed")).toHaveCount(0);
  689 | });
  690 | 
```