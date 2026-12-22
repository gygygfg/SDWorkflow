# Instructions

- Following Playwright test failed.
- Explain why, be concise, respect Playwright best practices.
- Provide a snippet of code with the fix, if possible.

# Test info

- Name: ui/tests/projects.spec.ts >> workflow node drag persists its position
- Location: ui/tests/projects.spec.ts:855:1

# Error details

```
Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
Call log:
  - navigating to "/ui/", waiting until "load"

```

# Test source

```ts
  756 | 	await page.getByLabel("角色外貌").fill("28 岁女性，黑色风衣");
  757 | 	await page.getByLabel("角色服装").fill("湿发贴脸");
  758 | 	await page.getByLabel("一致性约束").fill("左眉有疤");
  759 | 	await page.getByRole("button", { name: "保存到项目" }).click();
  760 | 	await expect(
  761 | 		page.locator(".character-list").getByText("林昭", { exact: true }),
  762 | 	).toBeVisible();
  763 | 
  764 | 	await page.getByTestId("tab-config").click();
  765 | 	await page.getByTestId("config-cat-prompts").click();
  766 | 	await expect(page.getByRole("heading", { name: "提示词编译" })).toBeVisible();
  767 | 	await page.getByTestId("open-prompt-editor").click();
  768 | 	await page.getByLabel("角色卡 林昭").check();
  769 | 	await page.getByLabel("主体").fill("雨夜对峙");
  770 | 	await page.getByRole("button", { name: "编译提示词" }).click();
  771 | 	const positive = page.locator(".prompt-positive");
  772 | 	await expect(positive).toContainText("林昭");
  773 | 	await expect(positive).toContainText("黑色风衣");
  774 | 	await expect(positive).toContainText("湿发贴脸");
  775 | 	await expect(positive).toContainText("左眉有疤");
  776 | });
  777 | 
  778 | test("style card applies prompt and negative", async ({ page }) => {
  779 | 	await page.goto("/ui/");
  780 | 	await createProject(page, `STYLE-PROMPT-${Date.now()}`);
  781 | 	await page.getByTestId("tab-config").click();
  782 | 	await page.getByTestId("config-cat-prompts").click();
  783 | 	await expect(page.getByRole("heading", { name: "提示词编译" })).toBeVisible();
  784 | 	await page.getByTestId("open-prompt-editor").click();
  785 | 
  786 | 	await page.getByLabel("风格卡").selectOption("ink-cinema");
  787 | 	await expect(page.getByText("水墨的色与光", { exact: false })).toBeVisible();
  788 | 	await expect(page.locator(".style-swatch")).toHaveCount(6);
  789 | 	// E2E 临时目录里没有参考包：显示下载入口，帧图片不出现。
  790 | 	await expect(page.getByRole("button", { name: /下载参考包/ })).toBeVisible();
  791 | 	await expect(page.locator(".style-frame")).toHaveCount(0);
  792 | 
  793 | 	await page.getByLabel("主体").fill("雨夜对峙");
  794 | 	await page.getByRole("button", { name: "编译提示词" }).click();
  795 | 	await expect(page.locator(".prompt-positive")).toContainText(
  796 | 		"国风电影感画面",
  797 | 	);
  798 | 	await expect(page.locator(".prompt-negative")).toContainText("高饱和");
  799 | });
  800 | 
  801 | test("compile prompt preview", async ({ page }) => {
  802 | 	await page.goto("/ui/");
  803 | 	await createProject(page, `PROMPT-PREVIEW-${Date.now()}`);
  804 | 	await page.getByTestId("tab-config").click();
  805 | 	await page.getByTestId("config-cat-prompts").click();
  806 | 	await page.getByTestId("open-prompt-editor").click();
  807 | 
  808 | 	await page.getByLabel("主体").fill("雨夜女剑客");
  809 | 	await page.getByLabel("动作").fill("拔剑转身");
  810 | 	await page.getByRole("button", { name: "编译提示词" }).click();
  811 | 
  812 | 	await expect(page.locator(".prompt-positive")).toContainText(
  813 | 		"主体：雨夜女剑客",
  814 | 	);
  815 | 	await expect(page.locator(".prompt-positive")).toContainText(
  816 | 		"动作：拔剑转身",
  817 | 	);
  818 | 	await expect(page.locator(".prompt-negative")).toContainText("负面");
  819 | });
  820 | 
  821 | test("create, save and run a workflow", async ({ page }) => {
  822 | 	await page.goto("/ui/");
  823 | 	const project = `WF-${Date.now()}`;
  824 | 	await createProject(page, project);
  825 | 
  826 | 	await page.getByTestId("tab-config").click();
  827 | 	await page.getByTestId("config-cat-workflows").click();
  828 | 	await page.getByRole("button", { name: "工程", exact: true }).click();
  829 | 	const name = `WF-E2E-${Date.now()}`;
  830 | 	await page.getByLabel("工作流名称").fill(name);
  831 | 	await page.getByRole("button", { name: "新建工程工作流" }).click();
  832 | 	await expect(page.getByText("revision 1", { exact: true })).toBeVisible();
  833 | 	await expect(page.getByText("1 个节点")).toBeVisible();
  834 | 
  835 | 	// 用节点表单加一个依赖节点，不手写 JSON。
  836 | 	await page.getByRole("button", { name: /添加节点/ }).click();
  837 | 	await page.getByLabel("节点 2 提示词").fill("续写 {{n1.text}}");
  838 | 	await page.getByLabel("节点 2 依赖 n1").check();
  839 | 	await page.getByRole("button", { name: "保存到项目", exact: true }).click();
  840 | 	await expect(page.getByText("revision 2", { exact: true })).toBeVisible();
  841 | 
  842 | 	// 输入用键值表单；E2E 服务没有 models/text，运行应明确失败。
  843 | 	await page.getByLabel("输入键").fill("topic");
  844 | 	await page.getByLabel("输入值").fill("猫");
  845 | 	await page.getByRole("button", { name: "添加输入" }).click();
  846 | 	await page.getByRole("button", { name: "运行工作流" }).click();
  847 | 	await expect(page.getByText("已排队运行")).toBeVisible();
  848 | 	await expect(
  849 | 		page.locator(".diagnostics-list").getByText("failed"),
  850 | 	).toBeVisible();
  851 | 	await expect(page.getByText(/未配置 models\/text/)).toBeVisible();
  852 | 	await expect(page.getByRole("button", { name: "重试" })).toBeVisible();
  853 | });
  854 | 
  855 | test("workflow node drag persists its position", async ({ page, request }) => {
> 856 | 	await page.goto("/ui/");
      |             ^ Error: page.goto: Protocol error (Page.navigate): Cannot navigate to invalid URL
  857 | 	const project = `WFPOS-${Date.now()}`;
  858 | 	await createProject(page, project);
  859 | 
  860 | 	await page.getByTestId("tab-config").click();
  861 | 	await page.getByTestId("config-cat-workflows").click();
  862 | 	await page.getByRole("button", { name: "工程", exact: true }).click();
  863 | 	await page.getByLabel("工作流名称").fill("拖拽布局流程");
  864 | 	await page.getByRole("button", { name: "新建工程工作流" }).click();
  865 | 	await expect(page.getByText("1 个节点")).toBeVisible();
  866 | 
  867 | 	const node = page.getByTestId("workflow-node-n1");
  868 | 	await expect(node).toBeVisible();
  869 | 	const beforeX = Number(await node.getAttribute("data-x"));
  870 | 	await node.scrollIntoViewIfNeeded();
  871 | 	const box = await node.boundingBox();
  872 | 	expect(box).not.toBeNull();
  873 | 	if (!box) return;
  874 | 	await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  875 | 	await page.mouse.down();
  876 | 	await page.mouse.move(
  877 | 		box.x + box.width / 2 + 90,
  878 | 		box.y + box.height / 2 + 40,
  879 | 		{ steps: 6 },
  880 | 	);
  881 | 	await page.mouse.up();
  882 | 	await expect
  883 | 		.poll(async () => Number(await node.getAttribute("data-x")))
  884 | 		.toBeGreaterThan(beforeX);
  885 | 
  886 | 	await page.getByRole("button", { name: "保存到项目", exact: true }).click();
  887 | 	await expect(page.getByText("revision 2", { exact: true })).toBeVisible();
  888 | 
  889 | 	const projects = (
  890 | 		await (await request.get("/api/v1/projects?limit=100")).json()
  891 | 	).data as Array<{ id: string; name: string }>;
  892 | 	const projectId = must(projects.find((item) => item.name === project)).id;
  893 | 	const workflows = (
  894 | 		await (await request.get(`/api/v1/projects/${projectId}/workflows`)).json()
  895 | 	).data as Array<{
  896 | 		id: string;
  897 | 		name: string;
  898 | 		doc: { nodes: Array<{ position?: { x: number; y: number } }> };
  899 | 	}>;
  900 | 	const saved = must(workflows.find((item) => item.name === "拖拽布局流程"));
  901 | 	expect(saved.doc.nodes[0]?.position?.x).toBeGreaterThan(beforeX);
  902 | });
  903 | 
  904 | test("workflow node parameter details are editable and persisted", async ({
  905 | 	page,
  906 | 	request,
  907 | }) => {
  908 | 	await page.goto("/ui/");
  909 | 	const project = `WFPARAM-${Date.now()}`;
  910 | 	await createProject(page, project);
  911 | 
  912 | 	await page.getByTestId("tab-config").click();
  913 | 	await page.getByTestId("config-cat-workflows").click();
  914 | 	await page.getByRole("button", { name: "工程", exact: true }).click();
  915 | 	await page.getByLabel("工作流名称").fill("参数明细流程");
  916 | 	await page.getByRole("button", { name: "新建工程工作流" }).click();
  917 | 	await expect(page.getByText("1 个节点")).toBeVisible();
  918 | 
  919 | 	await page.getByRole("button", { name: /添加节点/ }).click();
  920 | 	await page.getByRole("button", { name: /添加节点/ }).click();
  921 | 	await page.getByLabel("节点 2 提示词").fill("讨论 {{input.topic}}");
  922 | 	await page.getByLabel("节点 3 提示词").fill("画 {{style}}");
  923 | 
  924 | 	const node1 = page.locator(".workflow-node").nth(0);
  925 | 	await expect(node1.locator(".workflow-node-details")).toContainText(
  926 | 		"options",
  927 | 	);
  928 | 	await expect(node1.locator(".workflow-node-details")).toContainText("matrix");
  929 | 	await expect(node1.locator(".workflow-node-details")).toContainText("loop");
  930 | 	await expect(node1.locator(".workflow-node-details")).toContainText(
  931 | 		"discussion",
  932 | 	);
  933 | 	await expect(node1.locator(".workflow-node-details")).toContainText(
  934 | 		"position",
  935 | 	);
  936 | 	await node1.getByLabel("节点 1 标签").fill("关键帧");
  937 | 	await node1.getByLabel("节点 1 执行条件").fill("{{input.topic}} contains 猫");
  938 | 	await node1.getByLabel("节点 1 options").fill('{"width":1024,"height":576}');
  939 | 	await node1.getByLabel("节点 1 matrix").fill('{"style":["水彩","油画"]}');
  940 | 	await node1.getByRole("button", { name: "应用节点参数" }).click();
  941 | 	await expect(node1.locator(".workflow-node-details")).toContainText("关键帧");
  942 | 	await expect(node1.locator(".workflow-node-details")).toContainText("水彩");
  943 | 
  944 | 	const node2 = page.locator(".workflow-node").nth(1);
  945 | 	await node2.getByLabel("节点 2 讨论参与者").fill("编剧, 导演");
  946 | 	await node2.getByLabel("节点 2 讨论轮数").fill("3");
  947 | 	await node2.getByRole("button", { name: "应用节点参数" }).click();
  948 | 
  949 | 	const node3 = page.locator(".workflow-node").nth(2);
  950 | 	await node3.getByLabel("节点 3 循环变量").fill("style");
  951 | 	await node3.getByLabel("节点 3 循环取值").fill("水彩, 油画");
  952 | 	await node3.getByRole("button", { name: "应用节点参数" }).click();
  953 | 
  954 | 	await page.getByRole("button", { name: "保存到项目", exact: true }).click();
  955 | 	await expect(page.getByText("revision 2", { exact: true })).toBeVisible();
  956 | 
```