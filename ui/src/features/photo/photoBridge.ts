/**
 * 内置 P 图与 Agent 之间的桥。
 *
 * 浏览器在 App 层维持一条 `/photo/events` SSE；Agent 的 photo_* 工具把命令推过来，
 * App 找到当前挂载的 P 图（这里注册的 api）执行，再把结果 POST 回 `/photo/ack`。
 * 没打开 P 图时直接回执失败，工具不会假装成功。
 */

export type PhotoCommand = { command: string; args?: Record<string, unknown> };

export type PhotoApi = {
  assetId: string;
  apply: (cmd: PhotoCommand) => Promise<unknown>;
};

let current: PhotoApi | null = null;

export function setPhotoApi(api: PhotoApi | null) {
  current = api;
}

export function getPhotoApi(): PhotoApi | null {
  return current;
}

/** 打开图片后等编辑器挂载并注册（不轮询：小步 setInterval，最多 4 秒）。 */
export function waitForPhotoApi(assetId: string, timeoutMs = 4000): Promise<PhotoApi | null> {
  return new Promise((resolve) => {
    const started = Date.now();
    const tick = () => {
      const api = getPhotoApi();
      if (api && api.assetId === assetId) {
        resolve(api);
        return;
      }
      if (Date.now() - started >= timeoutMs) {
        resolve(null);
        return;
      }
      window.setTimeout(tick, 80);
    };
    tick();
  });
}
