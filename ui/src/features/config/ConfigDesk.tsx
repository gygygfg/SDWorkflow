import { useState } from 'react';

import { CharacterPanel } from '../characters/CharacterPanel';
import { BillingPanel } from '../cost/BillingPanel';
import { UsagePanel } from '../cost/UsagePanel';
import { DiagnosticsPanel } from '../diagnostics/DiagnosticsPanel';
import { UpdatePanel } from '../update/UpdatePanel';
import { WorkflowsPanel } from '../workflows/WorkflowsPanel';
import { AgentSettingsPanel } from './AgentSettingsPanel';
import { DesktopSettingsPanel } from './DesktopSettingsPanel';
import { MobilePairingPanel } from './MobilePairingPanel';
import { ModelSettingsPanel } from './ModelSettingsPanel';
import { PromptPanel } from '../prompts/PromptPanel';

type Props = {
  projectId: string | null;
};

type Cat =
  | 'prompts'
  | 'workflows'
  | 'characters'
  | 'models'
  | 'cost'
  | 'devices'
  | 'desktop'
  | 'agent'
  | 'update'
  | 'diagnostics';

const CATS: { id: Cat; label: string; hint: string; group: string }[] = [
  { id: 'prompts', label: '提示词', hint: '编译 / 风格 / 角色', group: '制作' },
  { id: 'workflows', label: '工作流', hint: 'DAG、运行记录', group: '制作' },
  { id: 'characters', label: '角色卡', hint: '人物一致性', group: '制作' },
  { id: 'models', label: '模型与供应商', hint: '地址 / 模型 / 开关', group: '模型' },
  { id: 'cost', label: '用量与账单', hint: '花费 / 对账', group: '系统' },
  { id: 'devices', label: '设备配对', hint: '手机 / 公网', group: '系统' },
  { id: 'desktop', label: '桌面', hint: '关窗行为 / 后台服务', group: '系统' },
  { id: 'agent', label: 'Agent 审批', hint: '工具确认', group: '系统' },
  { id: 'update', label: '更新', hint: '检查 / 安装', group: '系统' },
  { id: 'diagnostics', label: '诊断', hint: '计数 / 健康检查', group: '系统' },
];

/** 配置：左分类，右编辑器；模型、系统、制作分开，常用项不暴露原始 JSON。 */
export function ConfigDesk({ projectId }: Props) {
  const [cat, setCat] = useState<Cat>('models');
  const groups = Array.from(new Set(CATS.map((item) => item.group)));
  const needsProject =
    cat === 'prompts' || cat === 'workflows' || cat === 'characters';

  return (
    <>
      <aside className="sidebar config-sidebar">
        <div className="section-title">配置</div>
        {groups.map((group) => (
          <div className="config-group" key={group}>
            <div className="config-group-label">{group}</div>
            {CATS.filter((item) => item.group === group).map((item) => (
              <button
                key={item.id}
                className={cat === item.id ? 'config-cat on' : 'config-cat'}
                data-testid={`config-cat-${item.id}`}
                onClick={() => setCat(item.id)}
                title={item.hint}
              >
                {item.label}
              </button>
            ))}
          </div>
        ))}
        <p className="muted config-side-note">
          常用配置已按「制作 / 模型 / 系统」分开；模型、账单、桌面都用表单填写。
        </p>
      </aside>

      <main className="content config-desk">
        {needsProject && !projectId ? (
          <div className="main empty">
            <div>
              <h1>先选一个工程</h1>
              <p className="muted">提示词、工作流和角色卡都按工程保存。</p>
            </div>
          </div>
        ) : cat === 'prompts' ? (
          <PromptPanel projectId={projectId} />
        ) : cat === 'workflows' ? (
          <WorkflowsPanel projectId={projectId} />
        ) : cat === 'characters' ? (
          <CharacterPanel projectId={projectId!} />
        ) : cat === 'models' ? (
          <ModelSettingsPanel />
        ) : cat === 'cost' ? (
          <main className="main cost-settings">
            <UsagePanel />
            <BillingPanel />
          </main>
        ) : cat === 'devices' ? (
          <main className="main device-settings">
            <MobilePairingPanel />
          </main>
        ) : cat === 'desktop' ? (
          <DesktopSettingsPanel />
        ) : cat === 'agent' ? (
          <AgentSettingsPanel />
        ) : cat === 'update' ? (
          <main className="main update-settings">
            <UpdatePanel />
          </main>
        ) : (
          <main className="main diagnostics-settings">
            <DiagnosticsPanel />
          </main>
        )}
      </main>
    </>
  );
}
