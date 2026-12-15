import { expect, test } from '@playwright/test';

// 平台页：没有真实账号时不显示占位作品/指标；登录按钮要真的发起登录请求。
test('platform page shows config-driven empty state', async ({ page }) => {
  await page.goto('/ui/');
  await page.getByRole('button', { name: '平台', exact: true }).click();

  await expect(page.getByRole('heading', { name: '平台', exact: true })).toBeVisible();
  await expect(page.getByText('未对真实账号验收').first()).toBeVisible();
  await expect(page.locator('.platforms-desk').getByRole('button', { name: /抖音/ })).toBeVisible();
  await expect(page.locator('.platforms-desk').getByRole('button', { name: /快手/ })).toBeVisible();
  await expect(page.getByText(/未登录 \/ 未连接/)).toBeVisible();
  await expect(page.getByText(/还没有同步过/)).toBeVisible();
  await expect(page.getByText(/不会显示假作品或假指标/)).toBeVisible();
  // 没有登录就不该出现任何指标数字（只允许 — 占位）。
  await expect(page.locator('.platform-metric')).toHaveCount(0);
});

test('login button starts a real login request', async ({ page }) => {
  await page.goto('/ui/');
  await page.getByRole('button', { name: '平台', exact: true }).click();

  const response = page.waitForResponse(
    (resp) =>
      resp.url().includes('/api/v1/platforms/douyin/login') &&
      resp.request().method() === 'POST',
  );
  await page.getByRole('button', { name: '登录', exact: true }).click();
  const loginResponse = await response;
  expect([202, 503]).toContain(loginResponse.status());

  // 成功会显示等待扫码；本机没有图形界面/浏览器时显示明确错误，两者都必须如实。
  await expect(
    page
      .getByText('等待人工登录')
      .or(page.getByText(/打开登录窗口失败/)),
  ).toBeVisible();
});
