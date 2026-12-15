import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';

import { agentApi } from '../../shared/api/agent';
import type { CostAsk, CostConfidence, CostDecision } from '../../shared/api/types';

const CONFIDENCE_LABEL: Record<CostConfidence, string> = {
  official: '价格表精确匹配',
  estimated: '按模型名估算',
  fallback: '保守默认价（必须确认）',
  free: '免费',
};

/**
 * 全局花费确认弹窗：Agent 对话和作业 worker 共用同一队列。
 * 不管确认由谁发起，用户看到的是同一个挂起项。
 */
export function CostPrompt() {
  const queryClient = useQueryClient();

  const pending = useQuery({
    queryKey: ['cost-pending'],
    queryFn: async () => (await agentApi.costPending()).data[0] ?? null,
    refetchInterval: 1500,
  });

  const budget = useQuery({
    queryKey: ['cost-budget'],
    queryFn: async () => (await agentApi.costBudget()).data,
    refetchInterval: 5000,
  });

  const decide = useMutation({
    mutationFn: ({
      id,
      decision,
    }: {
      id: string;
      decision: CostDecision;
    }) => agentApi.decideCost(id, decision),
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: ['cost-pending'] });
      void queryClient.invalidateQueries({ queryKey: ['cost-budget'] });
      void queryClient.invalidateQueries({ queryKey: ['agent-session'] });
      void queryClient.invalidateQueries({ queryKey: ['agent-sessions'] });
    },
  });

  const ask = pending.data;
  if (!ask) return null;

  const error = decide.error instanceof Error ? decide.error.message : null;
  const budgetText = budget.data
    ? budget.data.monthly_cap > 0
      ? `本月已用 ${budget.data.currency} ${budget.data.spent.toFixed(2)} / ${budget.data.monthly_cap.toFixed(2)}`
      : `本月已用 ${budget.data.currency} ${budget.data.spent.toFixed(2)}（不限额）`
    : null;

  return <CostDialog ask={ask} budgetText={budgetText} pending={decide.isPending} error={error} onDecide={(decision) => decide.mutate({ id: ask.id, decision })} />;
}

function CostDialog({
  ask,
  budgetText,
  pending,
  error,
  onDecide,
}: {
  ask: CostAsk;
  budgetText: string | null;
  pending: boolean;
  error: string | null;
  onDecide: (decision: CostDecision) => void;
}) {
  return (
    <div className="cost-overlay" role="dialog" aria-modal="true">
      <div className="cost-dialog">
        <header className="cost-dialog-head">
          <div>
            <h2>确认云端花费</h2>
            <p className="muted">{ask.summary}</p>
          </div>
          <span className="badge">{CONFIDENCE_LABEL[ask.confidence]}</span>
        </header>

        <div className="cost-total">
          {ask.currency} {ask.total.toFixed(4)}
        </div>

        <ul className="cost-items">
          {ask.items.map((item, index) => (
            <li key={`${item.label}-${index}`}>
              <span>{item.label}</span>
              <span className="muted">
                {item.quantity} {item.unit} × {item.unit_price}
              </span>
              <span>{item.subtotal.toFixed(4)}</span>
            </li>
          ))}
        </ul>

        {ask.note ? <p className="muted">{ask.note}</p> : null}
        <p className="muted">价格来源：{ask.source}</p>
        {budgetText ? <p className="muted">{budgetText}</p> : null}
        {!ask.local_available && ask.local_reason ? (
          <p className="muted">{ask.local_reason}</p>
        ) : null}
        {error ? <p className="form-error">{error}</p> : null}

        <div className="cost-actions">
          <button onClick={() => onDecide('approve')} disabled={pending}>
            {pending ? '处理中…' : '确认花费'}
          </button>
          {ask.local_available ? (
            <button
              className="ghost"
              onClick={() => onDecide('use_local')}
              disabled={pending}
            >
              改用本地
            </button>
          ) : null}
          <button
            className="ghost danger"
            onClick={() => onDecide('cancel')}
            disabled={pending}
          >
            取消
          </button>
        </div>
      </div>
    </div>
  );
}
