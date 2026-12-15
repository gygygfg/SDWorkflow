import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';

import { agentApi } from '../../shared/api/agent';

const DAYS = [7, 30, 90];

function money(value: number): string {
  return value.toFixed(value >= 1 ? 2 : 4);
}

function count(value: number): string {
  return value >= 10000 ? `${(value / 10000).toFixed(1)} 万` : value.toLocaleString();
}

function usageText(row: {
  prompt_tokens: number;
  completion_tokens: number;
  media_seconds: number;
  characters: number;
}): string {
  const parts: string[] = [];
  if (row.prompt_tokens || row.completion_tokens) {
    parts.push(`token ${count(row.prompt_tokens)} / ${count(row.completion_tokens)}`);
  }
  if (row.media_seconds > 0) parts.push(`${row.media_seconds.toFixed(1)} 秒`);
  if (row.characters > 0) parts.push(`${count(row.characters)} 字`);
  return parts.join(' · ') || '未回传用量';
}

export function UsagePanel() {
  const [days, setDays] = useState(30);
  const usage = useQuery({
    queryKey: ['cost-usage', days],
    queryFn: async () => (await agentApi.costUsage(days)).data,
    refetchOnWindowFocus: false,
  });
  const refresh = usage.refetch;
  const data = usage.data;

  return (
    <section className="panel usage-panel">
      <div className="section-title">
        费用用量与对账
        <span>{data ? `${data.days} 天 · ${data.calls} 次调用` : '…'}</span>
      </div>
      <div className="config-actions">
        <select value={days} onChange={(event) => setDays(Number(event.target.value))}>
          {DAYS.map((value) => (
            <option key={value} value={value}>
              最近 {value} 天
            </option>
          ))}
        </select>
        <button className="ghost" onClick={() => refresh()} disabled={usage.isFetching}>
          {usage.isFetching ? '刷新中…' : '刷新'}
        </button>
        {data ? (
          <span className="muted">
            估价 {data.currency} {money(data.estimated_total)} · 实际{' '}
            {data.currency} {money(data.actual_total)}
            {data.unsettled_calls > 0
              ? ` · ${data.unsettled_calls} 次未回传用量（按估价计）`
              : ''}
          </span>
        ) : null}
      </div>
      {usage.isLoading ? <p className="muted">加载用量…</p> : null}
      {usage.isError ? <p className="form-error">用量加载失败</p> : null}
      {data && data.rows.length === 0 ? (
        <p className="muted">这段时间还没有付费调用。</p>
      ) : null}
      <ul className="diagnostics-list">
        {data?.rows.map((row) => (
          <li key={`${row.provider}-${row.model}-${row.kind}`}>
            <span className="badge active">{row.kind}</span>
            <span className="version-value">
              {row.provider} / {row.model}
            </span>
            <span className="muted">{row.calls} 次</span>
            <span className="muted">{usageText(row)}</span>
            <span className="muted">
              估价 {money(row.estimated_total)} → 实际 {money(row.actual_total)}
            </span>
          </li>
        ))}
      </ul>
      <p className="muted">
        预算按放行时的估价累计（偏保守）；实际金额在 provider 回传 token/秒数后按
        `config/pricing.yaml` 重算，不会反推预算上限。
      </p>
    </section>
  );
}
