import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useState } from 'react';

import { charactersApi } from '../../shared/api/characters';
import { projectsApi } from '../../shared/api/projects';
import type { CharacterCard } from '../../shared/api/types';

type CharacterForm = {
  name: string;
  appearance: string;
  wardrobe: string;
  consistency: string;
  negative: string;
  ref_asset_ids: string[];
};

const EMPTY: CharacterForm = {
  name: '',
  appearance: '',
  wardrobe: '',
  consistency: '',
  negative: '',
  ref_asset_ids: [],
};

export function CharacterPanel({ projectId }: { projectId: string }) {
  const queryClient = useQueryClient();
  const cards = useQuery({
    queryKey: ['characters', projectId],
    queryFn: () => charactersApi.list(projectId),
  });
  const assets = useQuery({
    queryKey: ['assets', projectId],
    queryFn: () => projectsApi.assets(projectId, 100),
  });
  const [form, setForm] = useState<CharacterForm>({ ...EMPTY });
  const [editing, setEditing] = useState<CharacterCard | null>(null);

  useEffect(() => {
    setForm({ ...EMPTY });
    setEditing(null);
  }, [projectId]);

  const invalidate = () => {
    void queryClient.invalidateQueries({ queryKey: ['characters', projectId] });
    void queryClient.invalidateQueries({ queryKey: ['assets', projectId] });
  };

  const save = useMutation({
    mutationFn: () =>
      editing
        ? charactersApi.update(editing.id, form)
        : charactersApi.create(projectId, form),
    onSuccess: () => {
      setForm({ ...EMPTY });
      setEditing(null);
      invalidate();
    },
  });

  const remove = useMutation({
    mutationFn: (id: string) => charactersApi.remove(id),
    onSuccess: invalidate,
  });

  const toggleRef = (id: string) => {
    setForm((current) => {
      const active = current.ref_asset_ids.includes(id);
      if (active) {
        return {
          ...current,
          ref_asset_ids: current.ref_asset_ids.filter((item) => item !== id),
        };
      }
      if (current.ref_asset_ids.length >= 8) return current;
      return { ...current, ref_asset_ids: [...current.ref_asset_ids, id] };
    });
  };

  const edit = (card: CharacterCard) => {
    setEditing(card);
    setForm({
      name: card.name,
      appearance: card.appearance ?? '',
      wardrobe: card.wardrobe ?? '',
      consistency: card.consistency ?? '',
      negative: card.negative ?? '',
      ref_asset_ids: card.ref_asset_ids ?? [],
    });
  };

  const images = (assets.data?.data ?? []).filter(
    (asset) => asset.kind === 'image',
  );

  return (
    <section className="panel">
      <div className="section-title">
        角色卡
        <span>{cards.data?.data.length ?? 0}</span>
      </div>
      <p className="muted">
        项目级「同一个人」描述；编译提示词时按角色卡展开外貌、服装和一致性约束。
      </p>

      <ul className="character-list">
        {(cards.data?.data ?? []).map((card) => (
          <li key={card.id}>
            <div>
              <strong>{card.name}</strong>
              {card.appearance ? (
                <span className="muted"> · {card.appearance}</span>
              ) : null}
            </div>
            <div className="character-actions">
              <button className="ghost small" onClick={() => edit(card)}>
                编辑
              </button>
              <button
                className="ghost small danger-text"
                onClick={() => remove.mutate(card.id)}
                disabled={remove.isPending}
              >
                删除
              </button>
            </div>
          </li>
        ))}
        {cards.data && cards.data.data.length === 0 ? (
          <li className="muted">还没有角色卡</li>
        ) : null}
      </ul>

      <div className="character-form">
        <div className="prompt-grid">
          <label className="prompt-field">
            角色名
            <input
              aria-label="角色名"
              value={form.name}
              onChange={(event) =>
                setForm({ ...form, name: event.target.value })
              }
            />
          </label>
          <label className="prompt-field">
            服装
            <input
              aria-label="角色服装"
              value={form.wardrobe}
              onChange={(event) =>
                setForm({ ...form, wardrobe: event.target.value })
              }
            />
          </label>
        </div>
        <label className="prompt-field">
          外貌
          <input
            aria-label="角色外貌"
            value={form.appearance}
            onChange={(event) =>
              setForm({ ...form, appearance: event.target.value })
            }
          />
        </label>
        <label className="prompt-field">
          一致性约束
          <input
            aria-label="一致性约束"
            value={form.consistency}
            onChange={(event) =>
              setForm({ ...form, consistency: event.target.value })
            }
          />
        </label>
        <label className="prompt-field">
          负面提示
          <input
            aria-label="角色负面提示"
            value={form.negative}
            onChange={(event) =>
              setForm({ ...form, negative: event.target.value })
            }
          />
        </label>

        <div className="character-refs">
          <span className="muted">
            参考素材（最多 8 张，{form.ref_asset_ids.length}/8）
          </span>
          <div className="label-chips">
            {images.map((asset) => {
              const checked = form.ref_asset_ids.includes(asset.id);
              return (
                <label key={asset.id} className="muted">
                  <input
                    type="checkbox"
                    checked={checked}
                    onChange={() => toggleRef(asset.id)}
                    aria-label={`参考素材 ${asset.rel_path}`}
                  />{' '}
                  {asset.rel_path.split('/').pop()}
                </label>
              );
            })}
            {images.length === 0 ? (
              <span className="muted">先导入图片素材</span>
            ) : null}
          </div>
        </div>

        <div className="prompt-actions">
          <button
            onClick={() => save.mutate()}
            disabled={!form.name.trim() || save.isPending}
          >
            {save.isPending
              ? '保存中…'
              : editing
                ? '保存修改'
                : '新建角色'}
          </button>
          {editing ? (
            <button
              className="ghost"
              onClick={() => {
                setEditing(null);
                setForm({ ...EMPTY });
              }}
            >
              取消编辑
            </button>
          ) : null}
        </div>
        {save.error instanceof Error ? (
          <p className="form-error">{save.error.message}</p>
        ) : null}
        {remove.error instanceof Error ? (
          <p className="form-error">{remove.error.message}</p>
        ) : null}
      </div>
    </section>
  );
}
