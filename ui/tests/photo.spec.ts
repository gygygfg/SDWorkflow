import { expect, test } from '@playwright/test';

const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAk+Uzr4AAAAASUVORK5CYII=',
  'base64',
);

test('open the photo workspace, edit and export a new asset', async ({ page }) => {
  await page.goto('/ui/');
  const name = `PHOTO-${Date.now()}`;
  await page.getByTestId('tab-files').click();
  await page.getByLabel('新工程').fill(name);
  await page.getByRole('button', { name: '创建工程' }).click();
  await expect(page.locator('.editor-project')).toContainText(name);

  await page.getByLabel('导入素材').setInputFiles({
    name: 'photo.png',
    mimeType: 'image/png',
    buffer: PNG,
  });
  await expect(page.locator('.asset-list li')).toHaveCount(1);

  await page.getByRole('button', { name: 'P 图' }).click();
  await expect(page.locator('.pe')).toBeVisible();
  await expect(page.locator('.pe canvas').first()).toBeVisible();
  await page.screenshot({ path: 'test-results/photo-workspace.png', fullPage: true });

  // 画笔工具真实落笔 + 导出为新素材。
  await page.getByTestId('tool-brush').click();
  const canvas = page.locator('.pe canvas').first();
  const box = await canvas.boundingBox();
  expect(box).not.toBeNull();
  await page.mouse.move(box!.x + box!.width * 0.4, box!.y + box!.height * 0.4);
  await page.mouse.down();
  await page.mouse.move(box!.x + box!.width * 0.6, box!.y + box!.height * 0.5, { steps: 6 });
  await page.mouse.up();

  await page.getByTestId('photo-save').click();
  await expect(page.locator('.photo-toast')).toContainText('已导出为新素材');
  await expect(page.locator('.asset-list li')).toHaveCount(2);

  await page.getByRole('button', { name: '← 回剪辑' }).click();
  await expect(page.locator('.pe')).toHaveCount(0);
  await expect(page.locator('.timeline-editor')).toBeVisible();
});
