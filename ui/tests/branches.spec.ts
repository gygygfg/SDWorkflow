import { expect, test } from '@playwright/test';

const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=',
  'base64',
);

test('branches copy the timeline and keep revisions isolated', async ({
  page,
  request,
}) => {
  await page.goto('/ui/');
  const name = `BRANCH-${Date.now()}`;
  await page.getByTestId('tab-files').click();
  await page.getByLabel('新工程').fill(name);
  await page.getByRole('button', { name: '创建工程' }).click();
  await expect(page.getByTestId('project-select')).not.toHaveValue('');
  await expect(page.locator('.editor-project')).toContainText(name);

  // 新工程默认有 main 分支，并且是 current。
  await expect(page.getByLabel('当前分支')).toContainText('当前 main');
  await expect(page.getByLabel('选择分支')).toHaveValue(/.+/);

  await page.getByLabel('导入素材').setInputFiles({
    name: 'branch.png',
    mimeType: 'image/png',
    buffer: PNG,
  });
  await expect(page.locator('.asset-list li')).toHaveCount(1);
  await page.getByRole('button', { name: '加入时间轴' }).click();
  await expect(page.locator('.timeline-clip')).toHaveCount(1);
  await page.getByTestId('editor-save').click();
  await expect(page.locator('.editor-project')).toContainText('revision 1');

  // 新建 alt：默认复制当前分支时间轴，但不自动切 current。
  await page.getByLabel('新分支名').fill('alt');
  await page.getByRole('button', { name: '新建分支' }).click();
  await expect(page.getByLabel('选择分支').locator('option')).toHaveCount(2);
  await expect(page.getByLabel('当前分支')).toContainText('当前 main');

  // 切到 alt：看到复制过来的 1 个 clip，revision 独立从 1 开始。
  await page.getByLabel('选择分支').selectOption('alt');
  await expect(page.getByLabel('当前分支')).toContainText('当前 alt');
  await expect(page.locator('.timeline-clip')).toHaveCount(1);
  await expect(page.locator('.editor-project')).toContainText('revision 1');

  // 在 alt 上改时间轴并保存，revision 走到 2。
  await page.getByRole('button', { name: '加入时间轴' }).click();
  await expect(page.locator('.timeline-clip')).toHaveCount(2);
  await page.getByTestId('editor-save').click();
  await expect(page.locator('.editor-project')).toContainText('revision 2');

  // 切回 main：内容还是 1 个 clip、revision 1，不受 alt 影响。
  await page.getByLabel('选择分支').selectOption('main');
  await expect(page.getByLabel('当前分支')).toContainText('当前 main');
  await expect(page.locator('.timeline-clip')).toHaveCount(1);
  await expect(page.locator('.editor-project')).toContainText('revision 1');

  // 再切回 alt：自己的 2 个 clip 和 revision 2 都还在。
  await page.getByLabel('选择分支').selectOption('alt');
  await expect(page.getByLabel('当前分支')).toContainText('当前 alt');
  await expect(page.locator('.timeline-clip')).toHaveCount(2);
  await expect(page.locator('.editor-project')).toContainText('revision 2');

  // 同名分支在界面上报 409。
  await page.getByLabel('新分支名').fill('alt');
  await page.getByRole('button', { name: '新建分支' }).click();
  await expect(page.getByText(/分支 alt 已存在/)).toBeVisible();

  // 回到 main，服务端分支列表与 current 一致。
  await page.getByLabel('选择分支').selectOption('main');
  await expect(page.getByLabel('当前分支')).toContainText('当前 main');

  const projects = (
    await (await request.get('/api/v1/projects?limit=100')).json()
  ).data as Array<{ id: string; name: string }>;
  const project = projects.find((item) => item.name === name);
  expect(project).toBeTruthy();
  const branches = (
    await (await request.get(`/api/v1/projects/${project!.id}/branches`)).json()
  ).data as Array<{ name: string; is_current: boolean }>;
  expect(branches.map((branch) => branch.name).sort()).toEqual(['alt', 'main']);
  expect(branches.find((branch) => branch.is_current)?.name).toBe('main');
});
