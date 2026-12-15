import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import { branchesApi } from '../../shared/api/branches';
import { timelineApi } from '../../shared/api/timeline';
import type { Asset, TimelineClip, TimelineDoc, TimelineTrack } from '../../shared/api/types';

const DEFAULT_CLIP_MS = 3000;

function cloneDoc(doc: TimelineDoc): TimelineDoc {
  return {
    ...doc,
    tracks: doc.tracks.map((track) => ({
      ...track,
      clips: track.clips.map((clip) => ({
        ...clip,
        ...(clip.transition ? { transition: { ...clip.transition } } : {}),
        ...(clip.transform ? { transform: { ...clip.transform } } : {}),
      })),
    })),
  };
}

function trackFor(doc: TimelineDoc, kind: TimelineTrack['kind']): TimelineTrack {
  const existing = doc.tracks.find((track) => track.kind === kind);
  if (existing) return existing;
  const track: TimelineTrack = {
    id: kind === 'video' ? 'v1' : kind === 'audio' ? 'a1' : 't1',
    kind,
    clips: [],
  };
  doc.tracks.push(track);
  return track;
}

function endOf(track: TimelineTrack): number {
  return track.clips.reduce(
    (max, clip) => Math.max(max, clip.start_ms + clip.duration_ms),
    0,
  );
}

function overlaps(track: TimelineTrack, start: number, duration: number, ignore?: string) {
  return track.clips.some(
    (clip) =>
      clip.id !== ignore &&
      start < clip.start_ms + clip.duration_ms &&
      start + duration > clip.start_ms,
  );
}

export function videoTracksOf(doc: TimelineDoc | null): TimelineTrack[] {
  return doc?.tracks.filter((track) => track.kind === 'video') ?? [];
}

export function useTimeline(projectId: string | null) {
  const queryClient = useQueryClient();
  const [doc, setDoc] = useState<TimelineDoc | null>(null);
  const [undo, setUndo] = useState<TimelineDoc[]>([]);
  const [redo, setRedo] = useState<TimelineDoc[]>([]);
  const [branchName, setBranchName] = useState('');
  const docRef = useRef<TimelineDoc | null>(null);
  docRef.current = doc;

  const branches = useQuery({
    queryKey: ['branches', projectId],
    enabled: !!projectId,
    queryFn: () => branchesApi.list(projectId!),
  });
  const currentBranch = branches.data?.data.find((branch) => branch.is_current);
  const branchId = currentBranch?.id;

  const timeline = useQuery({
    queryKey: ['timeline', projectId, branchId],
    enabled: !!projectId && !!branchId,
    queryFn: () => timelineApi.get(projectId!, branchId!),
  });

  useEffect(() => {
    setDoc(null);
    setUndo([]);
    setRedo([]);
  }, [projectId, branchId]);

  useEffect(() => {
    if (timeline.data) setDoc(cloneDoc(timeline.data.data.doc));
  }, [timeline.data]);

  const revision = timeline.data?.data.revision ?? 0;
  const dirty =
    !!doc &&
    !!timeline.data &&
    JSON.stringify(doc) !== JSON.stringify(timeline.data.data.doc);

  const mutate = useCallback((fn: (next: TimelineDoc) => void) => {
    const current = docRef.current;
    if (!current) return;
    const next = cloneDoc(current);
    fn(next);
    docRef.current = next;
    setDoc(next);
  }, []);

  const snapshot = useCallback(() => {
    const current = docRef.current;
    if (!current) return;
    setUndo((stack) => [...stack.slice(-49), cloneDoc(current)]);
    setRedo([]);
  }, []);

  const commit = useCallback(
    (fn: (next: TimelineDoc) => void) => {
      snapshot();
      mutate(fn);
    },
    [mutate, snapshot],
  );

  const undoOnce = useCallback(() => {
    setUndo((stack) => {
      if (stack.length === 0) return stack;
      const previous = stack[stack.length - 1];
      const current = docRef.current;
      if (current) setRedo((redoStack) => [...redoStack.slice(-49), cloneDoc(current)]);
      docRef.current = cloneDoc(previous);
      setDoc(docRef.current);
      return stack.slice(0, -1);
    });
  }, []);

  const redoOnce = useCallback(() => {
    setRedo((stack) => {
      if (stack.length === 0) return stack;
      const next = stack[stack.length - 1];
      const current = docRef.current;
      if (current) setUndo((undoStack) => [...undoStack.slice(-49), cloneDoc(current)]);
      docRef.current = cloneDoc(next);
      setDoc(docRef.current);
      return stack.slice(0, -1);
    });
  }, []);

  const save = useMutation({
    mutationFn: () => {
      if (!doc || !projectId || !branchId) throw new Error('时间轴还没有加载完成');
      return timelineApi.save(projectId, branchId, doc, revision);
    },
    onSuccess: (result) => {
      setDoc(cloneDoc(result.data.doc));
      void queryClient.invalidateQueries({ queryKey: ['timeline', projectId, branchId] });
      void queryClient.invalidateQueries({ queryKey: ['export-check', projectId] });
    },
  });

  const switchBranch = useMutation({
    mutationFn: (target: string) => branchesApi.setCurrent(projectId!, target),
    onSuccess: () => {
      setDoc(null);
      void queryClient.invalidateQueries({ queryKey: ['branches', projectId] });
      void queryClient.invalidateQueries({ queryKey: ['timeline', projectId] });
    },
  });

  const createBranch = useMutation({
    mutationFn: () =>
      branchesApi.create(projectId!, {
        name: branchName.trim(),
        parent_branch_id: branchId,
        copy_timeline: true,
      }),
    onSuccess: () => {
      setBranchName('');
      void queryClient.invalidateQueries({ queryKey: ['branches', projectId] });
    },
  });

  const requestSwitch = async (target: string) => {
    if (!branchId || target === branchId) return;
    try {
      if (dirty) {
        if (!window.confirm('当前分支有未保存修改，先保存再切换？')) return;
        await save.mutateAsync();
      }
      await switchBranch.mutateAsync(target);
    } catch {
      /* 错误通过 mutation 状态展示 */
    }
  };

  const addAsset = useCallback(
    (asset: Asset, atMs: number, targetTrackId?: string) => {
      if (asset.kind !== 'image' && asset.kind !== 'video' && asset.kind !== 'audio') {
        return;
      }
      commit((next) => {
        const kind = asset.kind === 'audio' ? 'audio' : 'video';
        const track =
          kind === 'video' && targetTrackId
            ? next.tracks.find((item) => item.kind === 'video' && item.id === targetTrackId)
            : undefined;
        const lane = track ?? trackFor(next, kind);
        const start = overlaps(lane, atMs, DEFAULT_CLIP_MS)
          ? endOf(lane)
          : atMs;
        lane.clips.push({
          id: `clip_${crypto.randomUUID()}`,
          asset_id: asset.id,
          start_ms: start,
          duration_ms: DEFAULT_CLIP_MS,
          label: asset.rel_path.split('/').pop() ?? asset.rel_path,
        });
      });
    },
    [commit],
  );

  const addText = useCallback(
    (text: string, atMs: number) => {
      const value = text.trim();
      if (!value) return;
      commit((next) => {
        const lane = trackFor(next, 'text');
        lane.clips.push({
          id: `clip_${crypto.randomUUID()}`,
          asset_id: null,
          start_ms: atMs,
          duration_ms: DEFAULT_CLIP_MS,
          label: value,
          text: value,
        });
      });
    },
    [commit],
  );

  const addTrack = useCallback(
    (kind: 'video' | 'audio') => {
      commit((next) => {
        const count = next.tracks.filter((track) => track.kind === kind).length;
        const prefix = kind === 'video' ? 'v' : 'a';
        next.tracks.push({ id: `${prefix}${count + 1}`, kind, clips: [] });
      });
    },
    [commit],
  );

  const removeClip = useCallback(
    (clipId: string) => {
      commit((next) => {
        for (const track of next.tracks) {
          track.clips = track.clips.filter((clip) => clip.id !== clipId);
        }
      });
    },
    [commit],
  );

  const updateClip = useCallback(
    (clipId: string, patch: Partial<TimelineClip>, record = true) => {
      const apply = (next: TimelineDoc) => {
        for (const track of next.tracks) {
          const clip = track.clips.find((item) => item.id === clipId);
          if (!clip) continue;
          Object.assign(clip, patch);
          if (clip.transition && clip.transition.duration_ms > clip.duration_ms) {
            clip.transition.duration_ms = clip.duration_ms;
          }
          return;
        }
      };
      if (record) commit(apply);
      else mutate(apply);
    },
    [commit, mutate],
  );

  const splitAt = useCallback(
    (clipId: string, atMs: number) => {
      commit((next) => {
        for (const track of next.tracks) {
          const index = track.clips.findIndex((clip) => clip.id === clipId);
          if (index < 0) continue;
          const clip = track.clips[index];
          if (atMs <= clip.start_ms + 100 || atMs >= clip.start_ms + clip.duration_ms - 100) {
            return;
          }
          const left = { ...clip, duration_ms: atMs - clip.start_ms };
          const right = {
            ...clip,
            id: `clip_${crypto.randomUUID()}`,
            start_ms: atMs,
            duration_ms: clip.start_ms + clip.duration_ms - atMs,
            transition: undefined,
          };
          track.clips.splice(index, 1, left, right);
          return;
        }
      });
    },
    [commit],
  );

  const durationMs = useMemo(() => {
    if (!doc) return 6000;
    let end = 0;
    for (const track of doc.tracks) end = Math.max(end, endOf(track));
    return Math.max(6000, end);
  }, [doc]);

  return {
    doc,
    setDoc,
    mutate,
    snapshot,
    commit,
    undo: undoOnce,
    redo: redoOnce,
    canUndo: undo.length > 0,
    canRedo: redo.length > 0,
    branches: branches.data?.data ?? [],
    currentBranch,
    branchId,
    branchName,
    setBranchName,
    requestSwitch,
    createBranch,
    switchBranch,
    timeline,
    revision,
    dirty,
    save,
    addAsset,
    addText,
    addTrack,
    removeClip,
    updateClip,
    splitAt,
    durationMs,
  };
}
