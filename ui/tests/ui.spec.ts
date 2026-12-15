import { expect, test } from '@playwright/test';

test('应用加载并显示顶栏工程选择器与服务状态', async ({ page }) => {
  await page.goto('/');
  await expect(page.locator('[data-testid="project-select"]')).toBeVisible();
  await expect(page.locator('[data-testid="stage-badge"]')).toBeVisible();
});
