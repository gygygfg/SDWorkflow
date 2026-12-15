import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useState } from 'react';

import { agentApi } from '../../shared/api/agent';

const DAYS = [7, 30, 90];

function money(value: number): string {
  return value.toFixed(value >= 1 ? 2 : 4);
}

function dayMs(value: string, endOfDay: boolean): number | null {
  if (!value) return null;
  const date = new Date(`${value}T00:00:00`);
  if (Number.isNaN(date.getTime())) return null;
  return date.getTime() + (endOfDay ? 86_399_999 : 0);
}

export function BillingPanel() {
  const queryClient = useQueryClient();
  const [days, setDays] = useState(30);
  const [provider, setProvider] = useState('deepseek');
  const [model, setModel] = useState('deepseek-chat');
  const [currency, setCurrency] = useState('CNY');
  const [total, setTotal] = useState('');
  const [start, setStart] = useState('');
  const [end, setEnd] = useState('');
  const [note, setNote] = useState('');
  const [message, setMessage] = useState<string | null>(null);

  const reconcile = useQuery({
    queryKey: ['cost-bills-reconcile', days, currency],
    queryFn: async () => (await agentApi.reconcileBills(days, currency)).data,
  });
  const refresh = reconcile.refetch;

  const invalidate = () => {
    void queryClient.invalidateQueries({ queryKey: ['cost-bills-reconcile'] });
  };

  const create = useMutation({
    mutationFn: () => {
      const periodStart = dayMs(start, false);
      const periodEnd = dayMs(end, true);
      if (!periodStart || !periodEnd) throw new Error('请选择账单周期');
      return agentApi.createBill({
        provider,
        model: model || null,
        currency,
        period_start: periodStart,
        period_end: periodEnd,
        total: Number(total),
        note: note || null,
      });
    },
    onSuccess: () => {
      setMessage('已导入账单');
      invalidate();
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '导入失败'),
  });

  const remove = useMutation({
    mutationFn: (id: string) => agentApi.deleteBill(id),
    onSuccess: () => {
      setMessage('已删除账单');
      invalidate();
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '删除失败'),
  });

  const data = reconcile.data;
  return (
    <section className="panel billing-panel">
      <div className="section-title">
        供应商账单对账
        <span>{data ? `${data.bills.length} 张账单` : '…'}</span>
      </div>
      <div className="config-actions">
        <select value={days} onChange={(event) => setDays(Number(event.target.value))}>
          {DAYS.map((value) => (
            <option key={value} value={value}>
              最近 {value} 天
            </option>
          ))}
        </select>
        <button className="ghost" onClick={() => refresh()} disabled={reconcile.isFetching}>
          {reconcile.isFetching ? '刷新中…' : '刷新'}
        </button>
        {data ? (
          <span className="muted">
            {data.currency} 账单 {money(data.bills_total)} · 实际用量{' '}
            {money(data.usage_actual)} · 差额 {money(data.diff)}
          </span>
        ) : null}
      </div>

      <div className="bill-form">
        <label>
          供应商
          <input value={provider} onChange={(event) => setProvider(event.target.value)} />
        </label>
        <label>
          模型（可空）
          <input value={model} onChange={(event) => setModel(event.target.value)} />
        </label>
        <label>
          币种
          <input value={currency} onChange={(event) => setCurrency(event.target.value)} />
        </label>
        <label>
          金额
          <input
            type="number"
            min={0}
            step={0.01}
            value={total}
            onChange={(event) => setTotal(event.target.value)}
          />
        </label>
        <label>
          周期开始
          <input type="date" value={start} onChange={(event) => setStart(event.target.value)} />
        </label>
        <label>
          周期结束
          <input type="date" value={end} onChange={(event) => setEnd(event.target.value)} />
        </label>
        <label>
          备注
          <input value={note} onChange={(event) => setNote(event.target.value)} />
        </label>
        <button onClick={() => create.mutate()} disabled={create.isPending}>
          {create.isPending ? '导入中…' : '导入账单'}
        </button>
      </div>
      {message ? <p className="muted">{message}</p> : null}

      {reconcile.isError ? <p className="form-error">账单对账加载失败</p> : null}
      {data && data.bills.length === 0 ? (
        <p className="muted">还没有账单；导入后这里会显示与程序用量的差额。</p>
      ) : null}
      <ul className="diagnostics-list">
        {data?.bills.map((row) => (
          <li key={row.bill.id}>
            <span className="badge active">{row.bill.provider}</span>
            <span className="version-value">{row.bill.model ?? '全部模型'}</span>
            <span className="muted">
              {new Date(row.bill.period_start).toLocaleDateString()} –{' '}
              {new Date(row.bill.period_end).toLocaleDateString()}
            </span>
            <span className="muted">
              账单 {money(row.bill.total)} · 实际 {money(row.usage_actual)} · 差额{' '}
              {money(row.diff)}
            </span>
            <span className="muted">{row.calls} 次</span>
            <button
              className="ghost small danger-text"
              onClick={() => remove.mutate(row.bill.id)}
              disabled={remove.isPending}
            >
              删除账单
            </button>
          </li>
        ))}
      </ul>
      <p className="muted">
        账单只用于对账，不参与花费确认或月度预算；差额 = 账单金额 - 程序记录的实际用量。
      </p>
    </section>
  );
}
