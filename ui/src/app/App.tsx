import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useRef, useState } from 'react';

import {
  AGENT_DEFAULT,
  AGENT_MAX,
  AGENT_MIN,
  SIDEBAR_DEFAULT,
  SIDEBAR_MAX,
  SIDEBAR_MIN,
  Splitter,
  readStoredWidth,
} from './Splitter';
import { AgentPanel } from '../features/agent/AgentPanel';
import { ToolApprovalPrompt } from '../features/agent/ToolApprovalPrompt';
import { AdobeOpenDialog } from '../features/adobe/AdobeOpenDialog';
import { BlockoutDesk } from '../features/blockout/BlockoutDesk';
import { ConfigDesk } from '../features/config/ConfigDesk';
import { CostPrompt } from '../features/cost/CostPrompt';
import { EditorDesk } from '../features/editor/EditorDesk';
import { ExportsDesk } from '../features/exports/ExportsDesk';
import { FilesDesk } from '../features/files/FilesDesk';
import { JobsDesk } from '../features/jobs/JobsDesk';
import { PlatformsDesk } from '../features/platforms/PlatformsDesk';
import { ReviewDesk } from '../features/review/ReviewDesk';
import { SourcesDesk } from '../features/sources/SourcesDesk';
import { jobsApi } from '../shared/api/jobs';
import { filesFromDataTransfer, isExternalFileDrag } from '../shared/dnd';
import { isAdobeProjectFile, type AdobeImportResult } from '../shared/api/adobe';
import { projectsApi } from '../shared/api/projects';
import { useRealtime } from '../shared/api/realtime';
import { systemApi } from '../shared/api/system';
import { nativeBridge, readCloseBehavior, useDesktopConfig } from '../shared/desktop';

export type View =
  | 'files'
  | 'editor'
  | 'review'
  | 'jobs'
  | 'blockout'
  | 'sources'
  | 'platforms'
  | 'exports'
  | 'config';

/** 顶栏工作台：左侧栏由各个 Desk 自己渲染，切换标签就换一整套左栏 + 主区。 */
const TABS: { id: View; label: string; title: string }[] = [
  { id: 'files', label: '文件', title: '文件：工程、工程包与导出记录（Alt+1）' },
  { id: 'editor', label: '剪辑', title: '剪辑：素材、预览与时间轴（Alt+2）' },
  { id: 'review', label: '审阅', title: '审阅：待审、返工与批量处理（Alt+3）' },
  { id: 'jobs', label: '任务', title: '任务：作业队列与运行记录（Alt+4）' },
  { id: 'blockout', label: '3D', title: '3D 白模（Alt+5）' },
  { id: 'sources', label: '素材源', title: '素材源与评测（Alt+6）' },
  { id: 'platforms', label: '平台', title: '平台登录与发布（Alt+7）' },
  { id: 'exports', label: '导出', title: '批次导出（Alt+8）' },
  { id: 'config', label: '配置', title: '配置：提示词、工作流、模型与系统（Alt+9）' },
];

const TAB_ORDER: View[] = TABS.map((tab) => tab.id);

export function App() {
  const queryClient = useQueryClient();
  const realtime = useRealtime();
  const [selectedId, setSelectedId] = useState<string | null>(() =>
    window.localStorage.getItem('sdw.project.id'),
  );
  const [view, setView] = useState<View>('editor');
  const [dropping, setDropping] = useState(false);
  const [uploadError, setUploadError] = useState<string | null>(null);
  const [agentCollapsed, setAgentCollapsed] = useState(
    () => window.localStorage.getItem('sdw.agent.collapsed') === '1',
  );
  // 窄屏抽屉：左栏和 Agent 都从侧边滑出，避免 800px 以下把内容挤成上下两截。
  const [mobileSidebar, setMobileSidebar] = useState(false);
  const [mobileAgent, setMobileAgent] = useState(false);
  // 文件页点最近素材 → 剪辑页直接选中它。
  const [pendingAssetId, setPendingAssetId] = useState<string | null>(null);
  const [adobeQueue, setAdobeQueue] = useState<File[]>([]);

  const layoutRef = useRef<HTMLDivElement>(null);
  const sidebarWidth = useRef(
    readStoredWidth('sdw.sidebar.w', SIDEBAR_DEFAULT, SIDEBAR_MIN, SIDEBAR_MAX),
  );
  const agentWidth = useRef(
    readStoredWidth('sdw.agent.w', AGENT_DEFAULT, AGENT_MIN, AGENT_MAX),
  );

  useEffect(() => {
    const layout = layoutRef.current;
    if (!layout) return;
    layout.style.setProperty('--sidebar-w', `${sidebarWidth.current}px`);
    layout.style.setProperty('--agent-w', `${agentWidth.current}px`);
  }, []);

  const health = useQuery({
    queryKey: ['health'],
    queryFn: () => systemApi.health(),
  });

  const projects = useQuery({
    queryKey: ['projects'],
    queryFn: () => projectsApi.list(100),
  });

  const jobs = useQuery({
    queryKey: ['jobs-summary'],
    queryFn: () => jobsApi.list(undefined, 100),
    refetchInterval: 15000,
  });

  const desktopConfig = useDesktopConfig();

  const projectList = projects.data?.data ?? [];
  const jobList = jobs.data?.data ?? [];
  const queued = jobList.filter((job) => job.state === 'queued').length;
  const running = jobList.filter((job) => job.state === 'running').length;

  const [initialProjectDone, setInitialProjectDone] = useState(false);
  useEffect(() => {
    if (initialProjectDone || projects.isLoading || !projects.data) return;
    setInitialProjectDone(true);
    if (!selectedId || !projectList.some((project) => project.id === selectedId)) {
      setSelectedId(projectList[0]?.id ?? null);
    }
  }, [initialProjectDone, projectList, projects.data, projects.isLoading, selectedId]);

  useEffect(() => {
    if (selectedId) window.localStorage.setItem('sdw.project.id', selectedId);
    else window.localStorage.removeItem('sdw.project.id');
  }, [selectedId]);

  // Alt+1…9 切换工作台；和 v1 一样，只认 Alt，避免和输入法/编辑器组合键打架。
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
      const next = TAB_ORDER[Number(event.key) - 1];
      if (!next) return;
      event.preventDefault();
      setView(next);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  useEffect(() => {
    window.localStorage.setItem('sdw.agent.collapsed', agentCollapsed ? '1' : '0');
  }, [agentCollapsed]);

  // 把「关闭窗口时后台运行/退出」同步给原生壳；浏览器里没有 sdwNative，调用是空操作。
  useEffect(() => {
    nativeBridge()?.setCloseBehavior?.(readCloseBehavior(desktopConfig.data));
  }, [desktopConfig.data]);

  // Esc 收起抽屉；切标签也收起，避免抽屉盖住刚切过去的页面。
  useEffect(() => {
    setMobileSidebar(false);
    setMobileAgent(false);
  }, [view]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setMobileSidebar(false);
        setMobileAgent(false);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  // 窗口拉宽后抽屉失效，收起状态，避免再变窄时莫名弹出。
  useEffect(() => {
    const onResize = () => {
      if (window.innerWidth > 1180) {
        setMobileSidebar(false);
        setMobileAgent(false);
      }
    };
    window.addEventListener('resize', onResize);
    return () => window.removeEventListener('resize', onResize);
  }, []);

  // 窄屏点左栏里的导航项后自动收起抽屉；导入框/标签编辑等操作不收起。
  useEffect(() => {
    if (!mobileSidebar) return;
    const onClick = (event: MouseEvent) => {
      if (window.innerWidth > 800) return;
      const target = event.target as HTMLElement | null;
      if (!target || !target.closest('.sidebar')) return;
      if (target.closest('input, select, textarea, .assets-panel, .create-project, .job-create, .label-form')) {
        return;
      }
      if (
        target.closest(
          '.project, .nav-button, .review-filter, .config-cat, .source-site, .platform-side, .export-project, .job-row',
        )
      ) {
        setMobileSidebar(false);
      }
    };
    document.addEventListener('click', onClick);
    return () => document.removeEventListener('click', onClick);
  }, [mobileSidebar]);

  // 全窗口文件拖放兜底：WebView2 的 OLE 拖放有时只在大窗口层给事件，
  // 子元素（素材栏/预览区）收不到 drop；这里统一接住，再让各栏自己也可以处理。
  useEffect(() => {
    const onOver = (event: DragEvent) => {
      if (!selectedId || !isExternalFileDrag(event.dataTransfer)) return;
      event.preventDefault();
      if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
      setDropping(true);
    };
    const onLeave = (event: DragEvent) => {
      if (!event.relatedTarget) setDropping(false);
    };
    const onDrop = (event: DragEvent) => {
      if (!selectedId || !isExternalFileDrag(event.dataTransfer)) return;
      const files = filesFromDataTransfer(event.dataTransfer);
      setDropping(false);
      if (files.length === 0) return;
      event.preventDefault();
      setUploadError(null);
      const adobeFiles = files.filter(isAdobeProjectFile);
      const mediaFiles = files.filter((file) => !isAdobeProjectFile(file));
      if (adobeFiles.length > 0) {
        setAdobeQueue((queue) => [...queue, ...adobeFiles]);
      }
      if (mediaFiles.length === 0) return;
      void (async () => {
        for (const file of mediaFiles) {
          try {
            await projectsApi.uploadAsset(selectedId, file);
          } catch (error) {
            setUploadError(
              error instanceof Error ? error.message : '导入素材失败',
            );
          }
        }
        void queryClient.invalidateQueries({ queryKey: ['assets', selectedId] });
        void queryClient.invalidateQueries({ queryKey: ['branch-assets', selectedId] });
        void queryClient.invalidateQueries({ queryKey: ['review-summary', selectedId] });
      })();
    };
    window.addEventListener('dragover', onOver, true);
    window.addEventListener('dragleave', onLeave, true);
    window.addEventListener('drop', onDrop, true);
    return () => {
      window.removeEventListener('dragover', onOver, true);
      window.removeEventListener('dragleave', onLeave, true);
      window.removeEventListener('drop', onDrop, true);
    };
  }, [queryClient, selectedId]);

  // 其它入口（素材栏导入、工程页拖放）发现 Adobe 工程时，统一交给打开对话框。
  useEffect(() => {
    const onAdobeFile = (event: Event) => {
      const file = (event as CustomEvent<File>).detail;
      if (file) setAdobeQueue((queue) => [...queue, file]);
    };
    window.addEventListener('sdw:adobe-file', onAdobeFile);
    return () => window.removeEventListener('sdw:adobe-file', onAdobeFile);
  }, []);

  // 点系统通知（Windows 桌面壳）→ 跳到任务页查看结果。
  useEffect(() => {
    const openJobs = () => setView('jobs');
    window.addEventListener('sdw:toast-click', openJobs);
    return () => window.removeEventListener('sdw:toast-click', openJobs);
  }, []);

  // Windows 桌面壳：界面主色跟随系统强调色（浏览器里没有 sdwNative，保持内置蓝）。
  useEffect(() => {
    const paint = (accent?: string) => {
      if (accent) document.documentElement.style.setProperty('--accent', accent);
    };
    paint((window as Window & { sdwNative?: { accent?: string } }).sdwNative?.accent);
    const onTheme = (event: Event) => {
      paint((event as CustomEvent<{ accent?: string }>).detail?.accent);
    };
    window.addEventListener('sdw:theme', onTheme);
    return () => window.removeEventListener('sdw:theme', onTheme);
  }, []);

  const healthy = health.data?.data.status === 'ok';
  const version = health.data?.data.version;
  const schema = health.data?.data.schema_version;
  const selected = projectList.find((project) => project.id === selectedId) ?? null;

  const desk = () => {
    switch (view) {
      case 'files':
        return (
          <FilesDesk
            projectId={selectedId}
            onSelectProject={setSelectedId}
            onOpenEditor={(assetId) => {
              if (assetId) setPendingAssetId(assetId);
              setView('editor');
            }}
            onAdobeFile={(file) => setAdobeQueue((queue) => [...queue, file])}
          />
        );
      case 'editor':
        return (
          <EditorDesk
            projectId={selectedId}
            onSelectProject={setSelectedId}
            onGoConfig={() => setView('config')}
            focusAssetId={pendingAssetId}
            onFocusConsumed={() => setPendingAssetId(null)}
          />
        );
      case 'review':
        return <ReviewDesk projectId={selectedId} />;
      case 'jobs':
        return <JobsDesk projectId={selectedId} />;
      case 'blockout':
        return <BlockoutDesk projectId={selectedId} />;
      case 'sources':
        return <SourcesDesk projectId={selectedId} />;
      case 'platforms':
        return <PlatformsDesk projectId={selectedId} />;
      case 'exports':
        return <ExportsDesk projectId={selectedId} />;
      case 'config':
        return <ConfigDesk projectId={selectedId} />;
      default:
        return null;
    }
  };

  return (
    <div className="app">
      <header className="topbar">
        <button
          className="ghost icon sidebar-toggle"
          data-testid="sidebar-toggle"
          aria-label="切换左栏"
          aria-expanded={mobileSidebar}
          title="展开 / 收起左栏（窄屏抽屉）"
          onClick={() => {
            setMobileSidebar((value) => !value);
            setMobileAgent(false);
          }}
        >
          <svg className="ui-icon" viewBox="0 0 16 16" width="15" height="15" aria-hidden="true">
            <rect x="1.5" y="2" width="13" height="12" rx="2.5" fill="none" stroke="currentColor" strokeWidth="1.2" />
            <path d="M5.6 2.2v11.6" stroke="currentColor" strokeWidth="1.2" />
            <path d="M8.4 5.6h4M8.4 8h4M8.4 10.4h4" stroke="currentColor" strokeWidth="1.1" strokeLinecap="round" opacity="0.65" />
          </svg>
        </button>
        <div className="logo" aria-label="SDWorkflow">
          <svg className="brand-mark" viewBox="0 0 32 32" width="28" height="28" aria-hidden="true">
            <defs>
              <linearGradient id="sdw-brand-grad" x1="5" y1="5" x2="27" y2="27" gradientUnits="userSpaceOnUse">
                <stop offset="0" stopColor="#7aa2f7" />
                <stop offset="1" stopColor="#bb9af7" />
              </linearGradient>
            </defs>
            <rect x="1" y="1" width="30" height="30" rx="8" fill="#11141c" stroke="#2c3342" />
            <rect x="3.4" y="3.4" width="25.2" height="25.2" rx="5.8" fill="none" stroke="url(#sdw-brand-grad)" strokeOpacity="0.28" strokeWidth="0.9" />
            <text
              x="15.7"
              y="22.1"
              textAnchor="middle"
              fontFamily="SimHei, '黑体', 'Microsoft YaHei', 'PingFang SC', 'Noto Sans CJK SC', sans-serif"
              fontSize="16.5"
              fontWeight="600"
              letterSpacing="0.2"
            >
              <tspan fill="#7aa2f7">S</tspan>
              <tspan fill="#bb9af7">D</tspan>
            </text>
          </svg>
          <span className="logo-word">
            <span className="logo-sd">
              <span className="logo-s">S</span>
              <span className="logo-d">D</span>
            </span>
            <em>Workflow</em>
          </span>
        </div>
        <select
          className="proj-select"
          data-testid="project-select"
          aria-label="切换工程"
          value={selectedId ?? ''}
          onChange={(event) => setSelectedId(event.target.value || null)}
        >
          {projectList.length === 0 ? <option value="">未打开工程</option> : null}
          {projectList.map((project) => (
            <option key={project.id} value={project.id}>
              {project.name}
            </option>
          ))}
        </select>
        <button
          className="ghost"
          data-testid="manage-projects"
          title="管理工程 / 导入工程包"
          onClick={() => setView('files')}
        >
          管理
        </button>
        <button
          className="ghost"
          data-testid="new-project"
          title="新建工程"
          onClick={() => {
            setView('files');
            window.setTimeout(() => {
              const input = document.getElementById('new-project-name') as HTMLInputElement | null;
              input?.scrollIntoView({ block: 'center' });
              input?.focus();
            }, 40);
          }}
        >
          ＋ 新工程
        </button>
        <span className={`badge stage ${healthy ? 'ok' : ''}`} data-testid="stage-badge">
          {health.isLoading ? '检查服务…' : healthy ? '服务在线' : '服务离线'}
        </span>

        <nav className="views" aria-label="主视图">
          {TABS.map((tab) => (
            <button
              key={tab.id}
              className={`view-tab ${view === tab.id ? 'on' : ''}`}
              data-testid={`tab-${tab.id}`}
              title={tab.title}
              onClick={() => setView(tab.id)}
            >
              {tab.label}
            </button>
          ))}
        </nav>

        <div className="spacer" />
        <button
          className="ghost agent-toggle"
          data-testid="agent-toggle"
          aria-label="切换 Agent"
          aria-expanded={mobileAgent}
          title="展开 / 收起 Agent（窄屏抽屉）"
          onClick={() => {
            const next = !mobileAgent;
            setMobileAgent(next);
            setMobileSidebar(false);
            if (next) setAgentCollapsed(false);
          }}
        >
          Agent
        </button>
        <button
          className="ghost queue-badge"
          data-testid="queue-badge"
          title="打开任务队列"
          onClick={() => setView('jobs')}
        >
          队列 <b>{queued}</b> / <b>{running}</b>
        </button>
        <span className="badge conn" data-testid="realtime-status" title="SSE 实时通道">
          <i className={`dot ${realtime}`} />
          {realtime === 'live' ? '实时' : realtime === 'offline' ? '离线' : '连接中'}
        </span>
      </header>

      <div
        className={`layout with-agent agent-drawer${agentCollapsed ? ' agent-collapsed' : ''}${
          mobileSidebar ? ' sidebar-open' : ''
        }${mobileAgent ? ' agent-open' : ''}`}
        ref={layoutRef}
      >
        {desk()}
        <AgentPanel
          compact
          collapsed={agentCollapsed}
          onToggle={() => setAgentCollapsed((value) => !value)}
        />
        <Splitter
          side="left"
          label="调整左栏宽度"
          layoutRef={layoutRef}
          widthRef={sidebarWidth}
          cssVar="--sidebar-w"
          storageKey="sdw.sidebar.w"
          fallback={SIDEBAR_DEFAULT}
          min={SIDEBAR_MIN}
          max={SIDEBAR_MAX}
        />
        {!agentCollapsed ? (
          <Splitter
            side="right"
            label="调整 Agent 宽度"
            layoutRef={layoutRef}
            widthRef={agentWidth}
            cssVar="--agent-w"
            storageKey="sdw.agent.w"
            fallback={AGENT_DEFAULT}
            min={AGENT_MIN}
            max={AGENT_MAX}
          />
        ) : null}
        {mobileSidebar || mobileAgent ? (
          <div
            className={`drawer-backdrop${mobileAgent ? ' agent' : ''}`}
            data-testid="drawer-backdrop"
            onClick={() => {
              setMobileSidebar(false);
              setMobileAgent(false);
            }}
          />
        ) : null}
      </div>

      <footer className="statusbar">
        <span className={healthy ? '' : 'offline'}>
          <i className={`dot ${healthy ? 'live' : 'bad'}`} />
          {healthy ? '服务在线' : '服务离线'}
        </span>
        <span>
          工程 <b>{projectList.length}</b>
        </span>
        <span>
          等待 <b>{queued}</b> · 正在工作 <b>{running}</b>
        </span>
        <span>
          当前 <b>{selected ? selected.name : '未打开'}</b>
        </span>
        <div className="spacer" />
        <span data-testid="app-version" title="服务端版本">
          版本 <b>{version ? `v${version}` : '…'}</b>
        </span>
        <span>schema <b>{schema ?? '…'}</b></span>
        <span data-testid="ui-build" title="界面构建时间；刷新后没变说明用了缓存">
          UI <b>{__UI_BUILD__}</b>
        </span>
      </footer>

      {uploadError ? (
        <div className="form-error global-upload-error" role="alert">
          {uploadError}
        </div>
      ) : null}
      {dropping ? <div className="global-drop-hint">松开导入素材到当前工程</div> : null}
      <CostPrompt />
      <ToolApprovalPrompt />

      {adobeQueue.length > 0 && selectedId ? (
        <AdobeOpenDialog
          projectId={selectedId}
          file={adobeQueue[0]}
          onClose={() => setAdobeQueue((queue) => queue.slice(1))}
          onOpenPhoto={(assetId) => {
            setPendingAssetId(assetId);
            setView('editor');
            setAdobeQueue((queue) => queue.slice(1));
          }}
          onImported={(result: AdobeImportResult) => {
            void queryClient.invalidateQueries({ queryKey: ['branches', selectedId] });
            void queryClient.invalidateQueries({ queryKey: ['timeline', selectedId] });
            void queryClient.invalidateQueries({ queryKey: ['assets', selectedId] });
            setView('editor');
            if (result.branch_id) {
              void queryClient.invalidateQueries({ queryKey: ['timeline', selectedId] });
            }
          }}
        />
      ) : null}
    </div>
  );
}
