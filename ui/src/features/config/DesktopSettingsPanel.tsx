import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';

import { configApi } from '../../shared/api/config';
import { systemApi } from '../../shared/api/system';
import {
  nativeBridge,
  readCloseBehavior,
  useDesktopConfig,
  type CloseBehavior,
} from '../../shared/desktop';

/** 配置 → 桌面：关闭窗口时后台运行还是退出进程。仅 Windows 桌面壳生效。 */
export function DesktopSettingsPanel() {
  const queryClient = useQueryClient();
  const resolved = useDesktopConfig();
  const behavior = readCloseBehavior(resolved.data);

  const health = useQuery({
    queryKey: ['health'],
    queryFn: () => systemApi.health(),
    refetchInterval: 15000,
  });

  const save = useMutation({
    mutationFn: (next: CloseBehavior) =>
      configApi.set('desktop', 'default', 'global', null, {
        close_behavior: next,
      }),
    onSuccess: (result) => {
      nativeBridge()?.setCloseBehavior?.(readCloseBehavior(result.data.value));
      void queryClient.invalidateQueries({ queryKey: ['desktop-config'] });
    },
  });

  const choose = (next: CloseBehavior) => {
    if (next === behavior || save.isPending) return;
    save.mutate(next);
  };

  const online = health.data?.data.status === 'ok';
  const version = health.data?.data.version;
  const native = Boolean(nativeBridge());

  return (
    <main className="main desktop-settings">
      <header className="project-header">
        <div>
          <h1>桌面</h1>
          <p className="muted">
            控制 Windows 桌面壳的关闭行为；后台服务与前台界面分开运行。
          </p>
        </div>
        <span className={`badge ${native ? 'active' : ''}`}>
          {native ? 'Windows 桌面版' : '浏览器'}
        </span>
      </header>

      <section className="panel">
        <div className="section-title">
          关闭窗口时
          <span>{behavior === 'tray' ? '后台运行' : '退出进程'}</span>
        </div>
        <div className="choice-cards" role="radiogroup" aria-label="关闭窗口行为">
          <button
            type="button"
            role="radio"
            aria-checked={behavior === 'tray'}
            className={`choice-card ${behavior === 'tray' ? 'on' : ''}`}
            data-testid="close-behavior-tray"
            onClick={() => choose('tray')}
            disabled={save.isPending}
          >
            <b>最小化到托盘</b>
            <span>
              窗口收进系统托盘，后台服务、下载和任务继续跑。再点一次桌面图标或托盘
              「显示」就回到前台。
            </span>
          </button>
          <button
            type="button"
            role="radio"
            aria-checked={behavior === 'exit'}
            className={`choice-card ${behavior === 'exit' ? 'on' : ''}`}
            data-testid="close-behavior-exit"
            onClick={() => choose('exit')}
            disabled={save.isPending}
          >
            <b>退出进程</b>
            <span>
              关闭窗口时同时停止后台服务；下次打开会重新启动服务并连接现有数据。
            </span>
          </button>
        </div>
        {save.isPending ? <p className="muted">保存中…</p> : null}
        {save.error instanceof Error ? (
          <p className="form-error">{save.error.message}</p>
        ) : null}
        {resolved.error instanceof Error ? (
          <p className="form-error">{resolved.error.message}</p>
        ) : null}
        <p className="muted desktop-hint">
          提示：无论选择哪一项，托盘右键「退出」都会强制结束前台与后台进程。
        </p>
      </section>

      <section className="panel">
        <div className="section-title">
          后台服务
          <span className={online ? 'ok-text' : 'muted'}>
            {online ? '在线' : '离线'}
          </span>
        </div>
        <p className="muted desktop-hint">
          前台界面启动时会先探测本地服务；连不上就自动拉起一个
          <code>sdwd --service</code> 后台进程。已经有服务时，再次打开应用只会把窗口
          拉到前台，不会再开第二个。
        </p>
        <p className="muted desktop-hint">
          当前版本：{version ? `v${version}` : '—'} · 服务地址：127.0.0.1（仅本机）
        </p>
      </section>
    </main>
  );
}
