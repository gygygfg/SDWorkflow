import { defineConfig, devices } from '@playwright/test';

// 多个 worktree 可能同时跑 E2E；允许用环境变量隔离端口和数据目录。
const PORT = Number(process.env.SDW_E2E_PORT ?? 8911);
const TLS_PORT = Number(process.env.SDW_E2E_TLS_PORT ?? PORT + 1000);
const HOME = process.env.SDW_E2E_HOME ?? '/tmp/opencode/sdw-v2-e2e';

export default defineConfig({
  testDir: './tests',
  timeout: 30_000,
  expect: { timeout: 10_000 },
  fullyParallel: false,
  workers: 1,
  reporter: [['list']],
  use: {
    baseURL: `http://127.0.0.1:${PORT}`,
    trace: 'retain-on-failure',
    ...devices['Desktop Chrome'],
  },
  webServer: {
    command: `rm -rf ${HOME} && SDW_HOME=${HOME} SDW_ADDR=127.0.0.1:${PORT} SDW_TLS_SELF_SIGNED=1 SDW_TLS_ADDR=127.0.0.1:${TLS_PORT} SDW_P2P=0 SDW_RELAY_ENROLL=0 SDW_UPDATE_URL= target/debug/sdwd`,
    cwd: '..',
    url: `http://127.0.0.1:${PORT}/health`,
    reuseExistingServer: false,
    timeout: 60_000,
    stdout: 'pipe',
    stderr: 'pipe',
  },
});
