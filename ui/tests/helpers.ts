import { expect, type Locator, type Page, type Route } from "@playwright/test";

export async function setManualImportAutoApprove(
	page: Page,
	autoApprove: boolean,
) {
	const response = await page.request.put(
		"/api/v1/config/review/manual_import?scope=global",
		{ data: { value: { auto_approve: autoApprove } } },
	);
	expect(response.ok()).toBeTruthy();
}

export async function setReviewAutoCheck(page: Page, enabled: boolean) {
	const response = await page.request.put(
		"/api/v1/config/review/auto_check?scope=global",
		{ data: { value: { enabled } } },
	);
	expect(response.ok()).toBeTruthy();
}

/** 在已打开的 /ui/ 页面创建工程并等待编辑器就绪。 */
export async function createProject(
	page: Page,
	name: string,
	options: {
		manualImportAutoApprove?: boolean;
		reviewAutoCheck?: boolean;
	} = {},
) {
	await setManualImportAutoApprove(
		page,
		options.manualImportAutoApprove ?? true,
	);
	await setReviewAutoCheck(page, options.reviewAutoCheck ?? false);
	await page.getByTestId("tab-files").click();
	await page.getByLabel("新工程").fill(name);
	await page.getByRole("button", { name: "创建工程" }).click();
	await expect(page.getByTestId("project-select")).not.toHaveValue("");
	await expect(page.locator(".editor-project")).toContainText(name);
}

/** 通过素材库的文件输入上传一张 PNG，并等待列表出现 1 条。 */
export async function uploadPngFile(page: Page, name: string, buffer: Buffer) {
	await page.getByLabel("导入素材").setInputFiles({
		name,
		mimeType: "image/png",
		buffer,
	});
	await expect
		.poll(async () => {
			if (await page.locator(".review-desk").count()) return "review";
			if (await page.locator(".asset-list li").count()) return "editor";
			return "";
		})
		.not.toBe("");
	if (await page.locator(".review-desk").count()) {
		await page.getByTestId("tab-editor").click();
		await page.locator(".asset-list .asset").first().click();
	}
	await expect(page.locator(".asset-list li")).toHaveCount(1);
}

/** 上传 PNG 并连续加入时间轴 count 次。 */
export async function addAssetToTimeline(
	page: Page,
	name: string,
	buffer: Buffer,
	count: number,
) {
	await uploadPngFile(page, name, buffer);
	const button = page.getByRole("button", { name: "加入时间轴" });
	for (let i = 0; i < count; i += 1) await button.click();
	await expect(page.locator(".timeline-clip")).toHaveCount(count);
}

export async function dispatchBrowserEvent(
	page: Page,
	name: string,
	detail: unknown,
) {
	await page.evaluate(
		(payload) => {
			const event = new window.CustomEvent(payload.name, {
				detail: payload.detail,
			});
			window.dispatchEvent(event);
		},
		{ name, detail },
	);
}

export async function selectAllText(locator: Locator): Promise<string> {
	return locator.evaluate((node) => {
		const selection = window.getSelection();
		const range = document.createRange();
		range.selectNodeContents(node);
		selection?.removeAllRanges();
		selection?.addRange(range);
		return selection?.toString() ?? "";
	});
}

export async function openProjectWorkflow(page: Page, name: string) {
	for (const testId of [
		"tab-config",
		"config-cat-workflows",
		"workflow-scope-project",
	]) {
		await page.getByTestId(testId).click();
	}
	await page.getByTestId("workflow-name").fill(name);
	await page.getByTestId("workflow-new").click();
}

export async function initializeProjectStorage(
	page: Page,
	projectId: string,
	options?: { collapseAgent?: boolean },
) {
	await page.addInitScript(
		({ id, collapseAgent }) => {
			window.localStorage.setItem("sdw.project.id", id);
			if (collapseAgent) {
				window.localStorage.setItem("sdw.agent.collapsed", "1");
			}
		},
		{ id: projectId, collapseAgent: Boolean(options?.collapseAgent) },
	);
}

export function agentRouteContext(route: Route) {
	const url = new URL(route.request().url());
	const method = route.request().method();
	return { url, method };
}

export async function expandAgentProcess(page: Page) {
	await page
		.locator(".agent-process-summary, .agent-run-summary")
		.first()
		.click();
}
