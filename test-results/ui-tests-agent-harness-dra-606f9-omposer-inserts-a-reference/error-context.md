# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/agent-harness.spec.ts >> dragging an asset into the agent composer inserts a reference
- Location: ui/tests/agent-harness.spec.ts:535:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  438 | 		current?.removeAllRanges();
  439 | 		current?.addRange(range);
  440 | 		return current?.toString() ?? "";
  441 | 	});
  442 | 	expect(selection).toContain('"timeout_secs"');
  443 | 	const contextMenuAllowed = await args.evaluate((node) =>
  444 | 		node.dispatchEvent(
  445 | 			new MouseEvent("contextmenu", {
  446 | 				bubbles: true,
  447 | 				cancelable: true,
  448 | 				button: 2,
  449 | 			}),
  450 | 		),
  451 | 	);
  452 | 	expect(contextMenuAllowed).toBe(true);
  453 | 
  454 | 	const userText = userCard.locator(".agent-content");
  455 | 	expect(await userText.evaluate((node) => getComputedStyle(node).userSelect)).toBe("text");
  456 | 	const messageSelection = await userText.evaluate((node) => {
  457 | 		const range = document.createRange();
  458 | 		range.selectNodeContents(node);
  459 | 		const current = window.getSelection();
  460 | 		current?.removeAllRanges();
  461 | 		current?.addRange(range);
  462 | 		return current?.toString() ?? "";
  463 | 	});
  464 | 	expect(messageSelection).toContain("帮我调整模型配置");
  465 | 	expect(
  466 | 		await userText.evaluate((node) =>
  467 | 			node.dispatchEvent(
  468 | 				new MouseEvent("contextmenu", {
  469 | 					bubbles: true,
  470 | 					cancelable: true,
  471 | 					button: 2,
  472 | 				}),
  473 | 			),
  474 | 		),
  475 | 	).toBe(false);
  476 | });
  477 | 
  478 | test("sending a message renders the user bubble before the model responds", async ({
  479 | 	page,
  480 | 	request,
  481 | }) => {
  482 | 	const projectId = await ensureAgentProject(page, request, "AGENT-OPTIMISTIC");
  483 | 	const session = await createAgentSession(request, projectId);
  484 | 	let releaseReply: (() => void) | null = null;
  485 | 	const replyGate = new Promise<void>((resolve) => {
  486 | 		releaseReply = resolve;
  487 | 	});
  488 | 	let sawPost = false;
  489 | 
  490 | 	await page.route(
  491 | 		new RegExp(`/api/v1/agent/sessions/${session.id}/messages$`),
  492 | 		async (route) => {
  493 | 			if (route.request().method() !== "POST") {
  494 | 				await route.continue();
  495 | 				return;
  496 | 			}
  497 | 			sawPost = true;
  498 | 			await replyGate;
  499 | 			await route.fulfill({
  500 | 				contentType: "application/json",
  501 | 				body: JSON.stringify({
  502 | 					data: { session, messages: [] },
  503 | 					meta: { request_id: "req-e2e-agent-optimistic" },
  504 | 				}),
  505 | 			});
  506 | 		},
  507 | 	);
  508 | 
  509 | 	await page.reload();
  510 | 	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
  511 | 	await selectAgentSession(dock, session.id);
  512 | 
  513 | 	try {
  514 | 		const input = dock.locator("textarea");
  515 | 		await input.fill("请立即显示这条用户消息");
  516 | 		await dock.getByRole("button", { name: "发送" }).click();
  517 | 		await expect.poll(() => sawPost).toBe(true);
  518 | 
  519 | 		const optimistic = dock
  520 | 			.locator(".agent-message.user")
  521 | 			.filter({ hasText: "请立即显示这条用户消息" });
  522 | 		await expect(optimistic).toBeVisible({ timeout: 1_000 });
  523 | 		const listBox = await dock.locator(".agent-messages").boundingBox();
  524 | 		const messageBox = await optimistic.boundingBox();
  525 | 		expect(listBox).not.toBeNull();
  526 | 		expect(messageBox).not.toBeNull();
  527 | 		expect(messageBox!.x + messageBox!.width).toBeGreaterThan(
  528 | 			listBox!.x + listBox!.width - 18,
  529 | 		);
  530 | 	} finally {
  531 | 		releaseReply?.();
  532 | 	}
  533 | });
  534 | 
  535 | test("dragging an asset into the agent composer inserts a reference", async ({
  536 | 	page,
  537 | }) => {
> 538 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  539 | 	await createProject(page, `AGENT-DRAG-${Date.now()}`);
  540 | 	const dock = page.getByRole("complementary", { name: "Agent 聊天栏" });
  541 | 	await dock.getByRole("button", { name: "新对话" }).click();
  542 | 	await expect(dock.locator("textarea")).toBeEnabled();
  543 | 	await uploadPngFile(page, "drag-to-agent.png", PNG_1X1);
  544 | 
  545 | 	const source = page.getByTestId("pool-item").first();
  546 | 	const target = page.locator("aside.agent-dock textarea");
  547 | 	await expect(source).toBeVisible();
  548 | 	const assetName = (await source.locator(".asset-path").textContent())?.trim();
  549 | 	expect(assetName).toBeTruthy();
  550 | 
  551 | 	const dataTransfer = await page.evaluateHandle(() => new DataTransfer());
  552 | 	await source.dispatchEvent("dragstart", { dataTransfer });
  553 | 	await target.dispatchEvent("dragover", { dataTransfer });
  554 | 	await target.dispatchEvent("drop", { dataTransfer });
  555 | 
  556 | 	await expect(target).toHaveValue(
  557 | 		new RegExp(
  558 | 			`\\[素材: ${(assetName ?? "").replace(/[.*+?^${}()|[\]\\]/g, "\\$&")} \\([^)]+\\)\\]`,
  559 | 		),
  560 | 	);
  561 | });
  562 | 
  563 | test("agent messages auto-scroll to the latest message", async ({
  564 | 	page,
  565 | 	request,
  566 | }) => {
  567 | 	const projectId = await ensureAgentProject(page, request, "AGENT-SCROLL");
  568 | 	const session = await createAgentSession(request, projectId);
  569 | 	const messages = Array.from({ length: 40 }, (_, index) => ({
  570 | 		id: `seed-${index}`,
  571 | 		session_id: session.id,
  572 | 		role: index % 2 === 0 ? "user" : "assistant",
  573 | 		content: `自动滚动测试消息 ${index}：${"内容".repeat(24)}`,
  574 | 		created_at: Date.now(),
  575 | 		tool_calls: [],
  576 | 	}));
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
```