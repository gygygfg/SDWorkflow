import { useMemo, useState } from 'react';

/** 工作流运行输入：常用键值对用表单；包含嵌套结构时才展开高级 JSON。 */
export function WorkflowInputEditor({
  value,
  onChange,
}: {
  value: string;
  onChange: (next: string) => void;
}) {
  const [newKey, setNewKey] = useState('');
  const [newValue, setNewValue] = useState('');

  const parsed = useMemo(() => {
    try {
      const data = JSON.parse(value) as unknown;
      return data && typeof data === 'object' && !Array.isArray(data)
        ? (data as Record<string, unknown>)
        : null;
    } catch {
      return null;
    }
  }, [value]);

  const setValue = (key: string, next: string) => {
    if (!parsed) return;
    onChange(JSON.stringify({ ...parsed, [key]: next }, null, 2));
  };

  const remove = (key: string) => {
    if (!parsed) return;
    const next = { ...parsed };
    delete next[key];
    onChange(JSON.stringify(next, null, 2));
  };

  const add = () => {
    const key = newKey.trim();
    if (!key || !parsed) return;
    onChange(JSON.stringify({ ...parsed, [key]: newValue }, null, 2));
    setNewKey('');
    setNewValue('');
  };

  return (
    <>
      {parsed ? (
        <div className="workflow-inputs">
          {Object.entries(parsed).map(([key, item]) => (
            <div className="workflow-input-row" key={key}>
              <code>{key}</code>
              <input
                aria-label={`输入 ${key}`}
                value={typeof item === 'string' ? item : JSON.stringify(item)}
                onChange={(event) => setValue(key, event.target.value)}
              />
              <button className="ghost small danger-text" onClick={() => remove(key)}>
                删除
              </button>
            </div>
          ))}
          <div className="workflow-input-row add">
            <input
              aria-label="输入键"
              placeholder="键，例如 topic"
              value={newKey}
              onChange={(event) => setNewKey(event.target.value)}
            />
            <input
              aria-label="输入值"
              placeholder="值"
              value={newValue}
              onChange={(event) => setNewValue(event.target.value)}
            />
            <button className="ghost small" onClick={add} disabled={!newKey.trim()}>
              添加输入
            </button>
          </div>
        </div>
      ) : (
        <p className="form-error">运行输入不是对象；展开下面的「高级：输入 JSON」修正。</p>
      )}

      <details className="workflow-advanced">
        <summary>高级：输入 JSON</summary>
        <textarea
          aria-label="工作流输入"
          value={value}
          onChange={(event) => onChange(event.target.value)}
          rows={6}
          spellCheck={false}
        />
      </details>
    </>
  );
}
