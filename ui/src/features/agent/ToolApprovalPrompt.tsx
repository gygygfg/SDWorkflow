import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';

import { agentApi } from '../../shared/api/agent';
import type { ToolDecision } from '../../shared/api/types';

/**
 * 工具调用审批：只有配置 `agent/approval` 后才会出现。
 * 挂起期间 Agent 请求保持连接，用户允许/拒绝后继续。
 */
export function ToolApprovalPrompt() {
  const queryClient = useQueryClient();
  const pending = useQuery({
    queryKey: ['tool-approval-pending'],
    queryFn: async () => (await agentApi.toolApprovals()).data[0] ?? null,
    refetchInterval: 1500,
  });

  const decide = useMutation({
    mutationFn: ({ id, decision }: { id: string; decision: ToolDecision }) =>
      agentApi.decideTool(id, decision),
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: ['tool-approval-pending'] });
      void queryClient.invalidateQueries({ queryKey: ['agent-session'] });
      void queryClient.invalidateQueries({ queryKey: ['agent-sessions'] });
    },
  });

  const ask = pending.data;
  if (!ask) return null;
  const error = decide.error instanceof Error ? decide.error.message : null;

  return (
    <div className="cost-overlay" role="dialog" aria-modal="true">
      <div className="cost-dialog">
        <header className="cost-dialog-head">
          <div>
            <h2>确认工具调用</h2>
            <p className="muted">Agent 想调用工具</p>
          </div>
          <span className="badge active">{ask.tool}</span>
        </header>

        <p className="muted">会话：{ask.session_id}</p>
        <pre className="tool-args">{JSON.stringify(ask.arguments, null, 2)}</pre>
        {error ? <p className="form-error">{error}</p> : null}

        <div className="cost-actions">
          <button
            onClick={() => decide.mutate({ id: ask.id, decision: 'approve' })}
            disabled={decide.isPending}
          >
            {decide.isPending ? '处理中…' : '允许'}
          </button>
          <button
            className="ghost danger"
            onClick={() => decide.mutate({ id: ask.id, decision: 'reject' })}
            disabled={decide.isPending}
          >
            拒绝
          </button>
        </div>
      </div>
    </div>
  );
}
