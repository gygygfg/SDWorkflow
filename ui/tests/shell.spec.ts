import { expect, test } from '@playwright/test';

test('new shell: tabs, asset sidebar and editor workspace', async ({ page }) => {
  await page.goto('/ui/');

  const name = `SMOKE-${Date.now()}`;
  await page.getByTestId('tab-files').click();
  await page.getByLabel('新工程').fill(name);
  await page.getByRole('button', { name: '创建工程' }).click();

  await expect(page.getByTestId('project-select')).toHaveValue(/.+/);
  await expect(page.locator('.asset-sidebar')).toBeVisible();
  await expect(page.locator('.upload-button')).toBeVisible();
  await expect(page.locator('.preview-stage')).toBeVisible();
  await expect(page.locator('.timeline-editor')).toBeVisible();
  await expect(page.locator('.view-tab', { hasText: 'Agent' })).toHaveCount(0);

  // 顶部标签切换时左侧栏跟着变。
  await page.getByTestId('tab-config').click();
  await expect(page.locator('.config-sidebar')).toBeVisible();
  await expect(page.getByTestId('config-cat-prompts')).toBeVisible();
  await page.getByTestId('tab-editor').click();
  await expect(page.locator('.asset-sidebar')).toBeVisible();

  await page.screenshot({ path: 'test-results/shell-editor.png', fullPage: true });
});
