import { expect, test } from '@playwright/test';

test('blockout template renders a png into assets', async ({ page, request }) => {
  await page.goto('/ui/');
  const webgl = await page.evaluate(() => {
    const canvas = document.createElement('canvas');
    return Boolean(canvas.getContext('webgl2') || canvas.getContext('webgl'));
  });
  test.skip(!webgl, 'headless browser has no WebGL');

  const name = `BLOCKOUT-${Date.now()}`;
  await page.getByTestId('tab-files').click();
  await page.getByLabel('新工程').fill(name);
  await page.getByRole('button', { name: '创建工程' }).click();
  await expect(page.getByTestId('project-select')).not.toHaveValue('');
  await expect(page.locator('.editor-project')).toContainText(name);

  await page.getByRole('button', { name: '3D' }).click();
  await expect(page.getByRole('heading', { name: '3D 白模' })).toBeVisible();
  await expect(page.locator('.blockout-viewer canvas')).toBeVisible();

  await page.getByRole('button', { name: '载入模板' }).click();
  await page.getByRole('button', { name: '保存白模' }).click();
  await expect(page.getByText(/已保存 revision 1/)).toBeVisible();

  await page.getByLabel('出图尺寸').selectOption('1024x1024');
  await page.getByLabel('出图通道').selectOption('depth');
  await page.getByRole('button', { name: '当前视角出图' }).click();
  await expect(page.getByText(/已导出 1 张/)).toBeVisible({ timeout: 20000 });
  await expect(page.locator('.blockout-export img')).toBeVisible();

  // 回到工作台，素材库里应多出一张白模出图。
  await page.getByRole('button', { name: '剪辑' }).click();
  await expect(page.locator('.asset-row')).toHaveCount(1);

  const projects = await request.get('/api/v1/projects');
  const list = (await projects.json()) as {
    data: Array<{ id: string; name: string }>;
  };
  const project = list.data.find((item) => item.name === name);
  expect(project).toBeTruthy();
  const assets = await request.get(`/api/v1/projects/${project!.id}/assets`);
  const assetList = (await assets.json()) as {
    data: Array<{ id: string; kind: string }>;
  };
  expect(assetList.data).toHaveLength(1);
  expect(assetList.data[0].kind).toBe('image');
  const labels = await request.get(`/api/v1/assets/${assetList.data[0].id}/labels`);
  const labelList = (await labels.json()) as {
    data: Array<{ key: string; value: string }>;
  };
  expect(
    labelList.data.some(
      (label) => label.key === 'origin' && label.value === 'blockout',
    ),
  ).toBe(true);
  expect(
    labelList.data.some(
      (label) =>
        label.key === 'blockout_channel' && label.value === 'depth',
    ),
  ).toBe(true);
});

test('blockout keyframe export writes animated frames', async ({
  page,
  request,
}) => {
  await page.goto('/ui/');
  const webgl = await page.evaluate(() => {
    const canvas = document.createElement('canvas');
    return Boolean(canvas.getContext('webgl2') || canvas.getContext('webgl'));
  });
  test.skip(!webgl, 'headless browser has no WebGL');

  const name = `SHAKE-${Date.now()}`;
  await page.getByTestId('tab-files').click();
  await page.getByLabel('新工程').fill(name);
  await page.getByRole('button', { name: '创建工程' }).click();
  await expect(page.getByTestId('project-select')).not.toHaveValue('');
  await expect(page.locator('.editor-project')).toContainText(name);

  await page.getByRole('button', { name: '3D' }).click();
  await expect(page.getByRole('heading', { name: '3D 白模' })).toBeVisible();
  await page.getByRole('button', { name: '载入模板' }).click();
  // 模板自带 2 个运镜关键帧。
  await expect(page.getByLabel('运镜时间')).toBeVisible();

  await page.getByLabel('出图模式').selectOption('keys');
  await page.getByLabel('出图通道').selectOption('rgb');
  await page.getByRole('button', { name: '导出运镜' }).click();
  await expect(page.getByText('已导出 2 张', { exact: false })).toBeVisible({
    timeout: 30000,
  });

  const projects = await request.get('/api/v1/projects');
  const list = (await projects.json()) as {
    data: Array<{ id: string; name: string }>;
  };
  const project = list.data.find((item) => item.name === name);
  expect(project).toBeTruthy();
  const assets = await request.get(`/api/v1/projects/${project!.id}/assets`);
  const assetList = (await assets.json()) as {
    data: Array<{ id: string; kind: string }>;
  };
  expect(assetList.data).toHaveLength(2);
  expect(assetList.data.every((asset) => asset.kind === 'image')).toBe(true);

  const indexTags: string[] = [];
  for (const asset of assetList.data) {
    const labels = await request.get(`/api/v1/assets/${asset.id}/labels`);
    const labelList = (await labels.json()) as {
      data: Array<{ key: string; value: string }>;
    };
    expect(
      labelList.data.some(
        (label) =>
          label.key === 'blockout_anim' && label.value === 'key',
      ),
    ).toBe(true);
    const index = labelList.data.find(
      (label) => label.key === 'blockout_key_index',
    );
    expect(index).toBeTruthy();
    indexTags.push(index!.value);
    expect(
      labelList.data.some((label) => label.key === 'blockout_time_ms'),
    ).toBe(true);
  }
  expect(indexTags.sort()).toEqual(['0', '1']);
});

test('blockout sequence composes a video asset', async ({ page, request }) => {
  test.setTimeout(120000);
  await page.goto('/ui/');
  const webgl = await page.evaluate(() => {
    const canvas = document.createElement('canvas');
    return Boolean(canvas.getContext('webgl2') || canvas.getContext('webgl'));
  });
  test.skip(!webgl, 'headless browser has no WebGL');

  const name = `BLOCKOUT-VIDEO-${Date.now()}`;
  await page.getByTestId('tab-files').click();
  await page.getByLabel('新工程').fill(name);
  await page.getByRole('button', { name: '创建工程' }).click();
  await expect(page.getByTestId('project-select')).not.toHaveValue('');
  await expect(page.locator('.editor-project')).toContainText(name);

  await page.getByRole('button', { name: '3D' }).click();
  await expect(page.getByRole('heading', { name: '3D 白模' })).toBeVisible();
  await page.getByRole('button', { name: '载入模板' }).click();

  await page.getByLabel('出图模式').selectOption('sequence');
  await page.getByLabel('序列帧率').selectOption('6');
  await page.getByLabel('出图尺寸').selectOption('1024x1024');
  await page.getByLabel('出图通道').selectOption('rgb');
  await page.getByRole('button', { name: '导出运镜' }).click();
  await expect(page.getByText('已导出 19 张', { exact: false })).toBeVisible({
    timeout: 60000,
  });

  await page
    .getByRole('button', { name: /合成视频（19 帧/ })
    .click();
  await expect(page.locator('.blockout-export video')).toBeVisible({
    timeout: 60000,
  });
  await expect(page.getByText('已入库', { exact: false })).toBeVisible();

  const projects = await request.get('/api/v1/projects');
  const list = (await projects.json()) as {
    data: Array<{ id: string; name: string }>;
  };
  const project = list.data.find((item) => item.name === name);
  expect(project).toBeTruthy();
  const assets = await request.get(`/api/v1/projects/${project!.id}/assets`);
  const assetList = (await assets.json()) as {
    data: Array<{ id: string; kind: string }>;
  };
  const videos = assetList.data.filter((asset) => asset.kind === 'video');
  expect(videos).toHaveLength(1);

  const labels = await request.get(`/api/v1/assets/${videos[0].id}/labels`);
  const labelList = (await labels.json()) as {
    data: Array<{ key: string; value: string }>;
  };
  const valueOf = (key: string) =>
    labelList.data.find((label) => label.key === key)?.value;
  expect(valueOf('origin')).toBe('blockout');
  expect(valueOf('blockout_anim')).toBe('sequence');
  expect(valueOf('blockout_channel')).toBe('rgb');
  expect(valueOf('blockout_fps')).toBe('6');
  expect(valueOf('blockout_frames')).toBe('19');
  expect(valueOf('blockout_duration_ms')).toBe('3166');
});
