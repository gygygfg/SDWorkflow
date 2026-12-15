import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect } from 'react';
import { useState } from 'react';

import { charactersApi } from '../../shared/api/characters';
import { promptsApi } from '../../shared/api/prompts';
import { stylesApi } from '../../shared/api/styles';
import type {
  CompilePromptRequest,
  PromptLanguage,
  PromptProvider,
} from '../../shared/api/types';

export function PromptPanel({ projectId }: { projectId: string | null }) {
  const queryClient = useQueryClient();
  const [provider, setProvider] = useState<PromptProvider>('generic');
  const [language, setLanguage] = useState<PromptLanguage>('zh');
  const [subject, setSubject] = useState('');
  const [action, setAction] = useState('');
  const [camera, setCamera] = useState('');
  const [lighting, setLighting] = useState('');
  const [style, setStyle] = useState('');
  const [negative, setNegative] = useState('');
  const [characterIds, setCharacterIds] = useState<string[]>([]);
  const [styleId, setStyleId] = useState('');

  const styles = useQuery({
    queryKey: ['styles'],
    queryFn: () => stylesApi.list(),
  });
  const selectedStyle = (styles.data?.data ?? []).find(
    (card) => card.id === styleId,
  );
  const styleAssets = useQuery({
    queryKey: ['style-assets'],
    queryFn: () => stylesApi.assets(),
  });
  const installStylePack = useMutation({
    mutationFn: (id: string) => stylesApi.installAsset(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['styles'] });
      void queryClient.invalidateQueries({ queryKey: ['style-assets'] });
    },
  });
  const stylePack = styleAssets.data?.data.packs[0];

  useEffect(() => {
    setCharacterIds([]);
  }, [projectId]);

  const characters = useQuery({
    queryKey: ['characters', projectId],
    queryFn: () => charactersApi.list(projectId as string),
    enabled: Boolean(projectId),
  });

  const compile = useMutation({
    mutationFn: () => {
      const request: CompilePromptRequest = {
        provider,
        language,
        subject,
        action,
        camera,
        lighting,
        style,
        negative: negative
          .split(',')
          .map((item) => item.trim())
          .filter(Boolean),
        aspect_ratio: '16:9',
        project_id: projectId,
        character_ids: characterIds,
        style_id: styleId || undefined,
      };
      return promptsApi.compile(request);
    },
  });

  const plan = compile.data?.data;

  return (
    <main className="main prompt-panel">
      <header className="project-header">
        <div>
          <h1>提示词编译</h1>
          <p className="muted">
            纯函数编译：镜头、角色、台词、风格 → 稳定的 PromptPlan。
          </p>
        </div>
      </header>

      <section className="panel">
        <div className="prompt-form">
          <label>
            Provider
            <select
              value={provider}
              onChange={(event) => setProvider(event.target.value as PromptProvider)}
            >
              <option value="generic">generic</option>
              <option value="h3_local">h3_local</option>
              <option value="comfy">comfy</option>
              <option value="seedance">seedance</option>
            </select>
          </label>
          <label>
            语言
            <select
              value={language}
              onChange={(event) => setLanguage(event.target.value as PromptLanguage)}
            >
              <option value="zh">中文</option>
              <option value="en">English</option>
            </select>
          </label>
        </div>

        <div className="prompt-field">
          角色卡
          <div className="label-chips">
            {(characters.data?.data ?? []).map((card) => (
              <label key={card.id} className="muted">
                <input
                  type="checkbox"
                  aria-label={`角色卡 ${card.name}`}
                  checked={characterIds.includes(card.id)}
                  onChange={() =>
                    setCharacterIds((current) =>
                      current.includes(card.id)
                        ? current.filter((id) => id !== card.id)
                        : [...current, card.id],
                    )
                  }
                />{' '}
                {card.name}
              </label>
            ))}
            {!projectId ? (
              <span className="muted">先选择一个工程</span>
            ) : characters.data && characters.data.data.length === 0 ? (
              <span className="muted">工程里还没有角色卡</span>
            ) : null}
          </div>
        </div>

        <label className="prompt-field">
          主体
          <input
            value={subject}
            onChange={(event) => setSubject(event.target.value)}
            placeholder="雨夜里的女剑客"
          />
        </label>
        <label className="prompt-field">
          风格卡
          <select
            aria-label="风格卡"
            value={styleId}
            onChange={(event) => setStyleId(event.target.value)}
          >
            <option value="">不用风格卡</option>
            <optgroup label="整片动效">
              {(styles.data?.data ?? [])
                .filter((card) => card.family !== 'drama')
                .map((card) => (
                  <option key={card.id} value={card.id}>
                    {card.name}
                    {card.en ? ` · ${card.en}` : ''}
                  </option>
                ))}
            </optgroup>
            <optgroup label="影视/短剧">
              {(styles.data?.data ?? [])
                .filter((card) => card.family === 'drama')
                .map((card) => (
                  <option key={card.id} value={card.id}>
                    {card.name}
                  </option>
                ))}
            </optgroup>
          </select>
        </label>
        {selectedStyle ? (
          <div className="style-card-preview">
            {selectedStyle.has_frame ? (
              <img
                className="style-frame"
                src={stylesApi.frameUrl(selectedStyle.id)}
                alt={`${selectedStyle.name} 参考帧`}
              />
            ) : null}
            <span className="muted">{selectedStyle.summary}</span>
            <span className="style-palette">
              {[
                selectedStyle.palette.bg,
                selectedStyle.palette.ink,
                selectedStyle.palette.accent,
                ...selectedStyle.palette.extra,
              ]
                .filter(Boolean)
                .slice(0, 6)
                .map((color, index) => (
                  <span
                    key={`${color}-${index}`}
                    className="style-swatch"
                    style={{ background: color }}
                    title={color}
                  />
                ))}
            </span>
            {!selectedStyle.has_frame && stylePack && !stylePack.installed ? (
              <span className="style-pack-actions">
                <button
                  className="ghost small"
                  onClick={() => installStylePack.mutate(stylePack.id)}
                  disabled={installStylePack.isPending}
                >
                  {installStylePack.isPending
                    ? '下载中…'
                    : `下载参考包（约 ${Math.round(stylePack.bytes / 1024 / 1024)}MB）`}
                </button>
              </span>
            ) : null}
            {installStylePack.error instanceof Error ? (
              <span className="form-error">{installStylePack.error.message}</span>
            ) : null}
          </div>
        ) : null}
        <div className="prompt-grid">
          <label className="prompt-field">
            动作
            <input value={action} onChange={(event) => setAction(event.target.value)} />
          </label>
          <label className="prompt-field">
            镜头
            <input value={camera} onChange={(event) => setCamera(event.target.value)} />
          </label>
          <label className="prompt-field">
            光线
            <input
              value={lighting}
              onChange={(event) => setLighting(event.target.value)}
            />
          </label>
          <label className="prompt-field">
            风格
            <input value={style} onChange={(event) => setStyle(event.target.value)} />
          </label>
        </div>
        <label className="prompt-field">
          额外负面词（逗号分隔）
          <input value={negative} onChange={(event) => setNegative(event.target.value)} />
        </label>

        <div className="prompt-actions">
          <button
            onClick={() => compile.mutate()}
            disabled={compile.isPending || !subject.trim()}
          >
            {compile.isPending ? '编译中…' : '编译提示词'}
          </button>
        </div>
        {compile.error instanceof Error ? (
          <p className="form-error">{compile.error.message}</p>
        ) : null}
      </section>

      {plan ? (
        <section className="panel">
          <div className="section-title">
            编译结果
            <span>{plan.sections.length} 段</span>
          </div>
          <pre className="prompt-positive">{plan.positive}</pre>
          <div className="prompt-negative">
            <strong>负面：</strong>
            {plan.negative}
          </div>
          {plan.truncated ? <p className="form-error">结果已按 max_chars 截断</p> : null}
        </section>
      ) : null}
    </main>
  );
}
