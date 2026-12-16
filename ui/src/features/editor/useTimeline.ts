import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { branchesApi } from "../../shared/api/branches";
import { timelineApi } from "../../shared/api/timeline";
import type {
	Asset,
	TimelineClip,
	TimelineDoc,
	TimelineTrack,
} from "../../shared/api/types";

const DEFAULT_CLIP_MS = 3000;

function newClipId() {
	return `clip_${crypto.randomUUID()}`;
}

function cloneClip(clip: TimelineClip): TimelineClip {
	return {
		...clip,
		...(clip.transition ? { transition: { ...clip.transition } } : {}),
		...(clip.transform ? { transform: { ...clip.transform } } : {}),
	};
}

function cloneDoc(doc: TimelineDoc): TimelineDoc {
	return {
		...doc,
		tracks: doc.tracks.map((track) => ({
			...track,
			clips: track.clips.map(cloneClip),
		})),
	};
}

function trackFor(
	doc: TimelineDoc,
	kind: TimelineTrack["kind"],
): TimelineTrack {
	const existing = doc.tracks.find((track) => track.kind === kind);
	if (existing) return existing;
	const track: TimelineTrack = {
		id: kind === "video" ? "v1" : kind === "audio" ? "a1" : "t1",
		kind,
		clips: [],
		muted: false,
		locked: false,
		hidden: false,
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

function overlaps(
	track: TimelineTrack,
	start: number,
	duration: number,
	ignore?: string,
) {
	return track.clips.some(
		(clip) =>
			clip.id !== ignore &&
			start < clip.start_ms + clip.duration_ms &&
			start + duration > clip.start_ms,
	);
}

function clampClipFields(clip: TimelineClip) {
	clip.speed = Math.min(8, Math.max(0.1, clip.speed ?? 1));
	clip.volume = Math.min(2, Math.max(0, clip.volume ?? 1));
	clip.fade_in_ms = Math.min(clip.duration_ms, Math.max(0, clip.fade_in_ms ?? 0));
	clip.fade_out_ms = Math.min(
		clip.duration_ms,
		Math.max(0, clip.fade_out_ms ?? 0),
	);
	if (clip.transition && clip.transition.duration_ms > clip.duration_ms) {
		clip.transition.duration_ms = clip.duration_ms;
	}
}

function findClipTrack(doc: TimelineDoc, clipId: string) {
	for (const track of doc.tracks) {
		const clip = track.clips.find((item) => item.id === clipId);
		if (clip) return { track, clip };
	}
	return null;
}

export function videoTracksOf(doc: TimelineDoc | null): TimelineTrack[] {
	return doc?.tracks.filter((track) => track.kind === "video") ?? [];
}

export function useTimeline(projectId: string | null) {
	const queryClient = useQueryClient();
	const [doc, setDoc] = useState<TimelineDoc | null>(null);
	const [undo, setUndo] = useState<TimelineDoc[]>([]);
	const [redo, setRedo] = useState<TimelineDoc[]>([]);
	const [branchName, setBranchName] = useState("");
	const [clipboard, setClipboard] = useState<{
		clip: TimelineClip;
		trackKind: TimelineTrack["kind"];
	} | null>(null);
	const docRef = useRef<TimelineDoc | null>(null);
	docRef.current = doc;

	const branches = useQuery({
		queryKey: ["branches", projectId],
		enabled: !!projectId,
		queryFn: () => branchesApi.list(projectId!),
	});
	const currentBranch = branches.data?.data.find((branch) => branch.is_current);
	const branchId = currentBranch?.id;

	const timeline = useQuery({
		queryKey: ["timeline", projectId, branchId],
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
			if (current)
				setRedo((redoStack) => [...redoStack.slice(-49), cloneDoc(current)]);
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
			if (current)
				setUndo((undoStack) => [...undoStack.slice(-49), cloneDoc(current)]);
			docRef.current = cloneDoc(next);
			setDoc(docRef.current);
			return stack.slice(0, -1);
		});
	}, []);

	const save = useMutation({
		mutationFn: () => {
			if (!doc || !projectId || !branchId)
				throw new Error("时间轴还没有加载完成");
			return timelineApi.save(projectId, branchId, doc, revision);
		},
		onSuccess: (result) => {
			setDoc(cloneDoc(result.data.doc));
			void queryClient.invalidateQueries({
				queryKey: ["timeline", projectId, branchId],
			});
			void queryClient.invalidateQueries({
				queryKey: ["export-check", projectId],
			});
		},
	});

	const switchBranch = useMutation({
		mutationFn: (target: string) => branchesApi.setCurrent(projectId!, target),
		onSuccess: () => {
			setDoc(null);
			void queryClient.invalidateQueries({ queryKey: ["branches", projectId] });
			void queryClient.invalidateQueries({ queryKey: ["timeline", projectId] });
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
			setBranchName("");
			void queryClient.invalidateQueries({ queryKey: ["branches", projectId] });
		},
	});

	const requestSwitch = async (target: string) => {
		if (!branchId || target === branchId) return;
		try {
			if (dirty) {
				if (!window.confirm("当前分支有未保存修改，先保存再切换？")) return;
				await save.mutateAsync();
			}
			await switchBranch.mutateAsync(target);
		} catch {
			/* 错误通过 mutation 状态展示 */
		}
	};

	const addAsset = useCallback(
		(asset: Asset, atMs: number, targetTrackId?: string) => {
			if (
				asset.kind !== "image" &&
				asset.kind !== "video" &&
				asset.kind !== "audio"
			) {
				return;
			}
			commit((next) => {
				const kind = asset.kind === "audio" ? "audio" : "video";
				const track =
					kind === "video" && targetTrackId
						? next.tracks.find(
								(item) => item.kind === "video" && item.id === targetTrackId,
							)
						: undefined;
				const lane = track ?? trackFor(next, kind);
				if (lane.locked) return;
				const start = overlaps(lane, atMs, DEFAULT_CLIP_MS)
					? endOf(lane)
					: atMs;
				lane.clips.push({
					id: newClipId(),
					asset_id: asset.id,
					start_ms: start,
					duration_ms: DEFAULT_CLIP_MS,
					label: asset.rel_path.split("/").pop() ?? asset.rel_path,
					enabled: true,
					speed: 1,
					volume: 1,
					fade_in_ms: 0,
					fade_out_ms: 0,
					source_in_ms: 0,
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
				const lane = trackFor(next, "text");
				if (lane.locked) return;
				lane.clips.push({
					id: newClipId(),
					asset_id: null,
					start_ms: atMs,
					duration_ms: DEFAULT_CLIP_MS,
					label: value,
					text: value,
					enabled: true,
					speed: 1,
					volume: 1,
					fade_in_ms: 0,
					fade_out_ms: 0,
					source_in_ms: 0,
				});
			});
		},
		[commit],
	);

	const addTrack = useCallback(
		(kind: "video" | "audio") => {
			commit((next) => {
				const count = next.tracks.filter((track) => track.kind === kind).length;
				const prefix = kind === "video" ? "v" : "a";
				next.tracks.push({
					id: `${prefix}${count + 1}`,
					kind,
					clips: [],
					muted: false,
					locked: false,
					hidden: false,
				});
			});
		},
		[commit],
	);

	const removeClip = useCallback(
		(clipId: string) => {
			commit((next) => {
				for (const track of next.tracks) {
					if (track.locked) continue;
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
					if (track.locked) return;
					const nextStart = patch.start_ms ?? clip.start_ms;
					const nextDuration = Math.max(100, patch.duration_ms ?? clip.duration_ms);
					if (overlaps(track, nextStart, nextDuration, clipId)) return;
					Object.assign(clip, patch);
					clip.start_ms = Math.max(0, nextStart);
					clip.duration_ms = nextDuration;
					clampClipFields(clip);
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
						if (track.locked) return;
					const clip = track.clips[index];
					if (
						atMs <= clip.start_ms + 100 ||
						atMs >= clip.start_ms + clip.duration_ms - 100
					) {
						return;
					}
					const left = { ...clip, duration_ms: atMs - clip.start_ms };
					clampClipFields(left);
					const right = {
						...clip,
						id: newClipId(),
						start_ms: atMs,
						duration_ms: clip.start_ms + clip.duration_ms - atMs,
						transition: undefined,
						source_in_ms: Math.max(
							0,
							Math.round(
								(clip.source_in_ms ?? 0) +
									(atMs - clip.start_ms) * (clip.speed ?? 1),
							),
						),
						fade_in_ms: 0,
					};
					clampClipFields(right);
					track.clips.splice(index, 1, left, right);
					return;
				}
			});
		},
		[commit],
	);

	const updateTrack = useCallback(
		(
			trackId: string,
			patch: Partial<Pick<TimelineTrack, "muted" | "locked" | "hidden">>,
			record = true,
		) => {
			const apply = (next: TimelineDoc) => {
				const track = next.tracks.find((item) => item.id === trackId);
				if (!track) return;
				Object.assign(track, patch);
			};
			if (record) commit(apply);
			else mutate(apply);
		},
		[commit, mutate],
	);

	const copyClip = useCallback(
		(clipId: string) => {
			const current = docRef.current;
			if (!current) return;
			const found = findClipTrack(current, clipId);
			if (!found) return;
			setClipboard({
				clip: cloneClip(found.clip),
				trackKind: found.track.kind,
			});
		},
		[],
	);

	const pasteClip = useCallback(
		(atMs: number, targetTrackId?: string): string | null => {
			if (!clipboard || !docRef.current) return null;
			const id = newClipId();
			let created = false;
			commit((next) => {
				let kind = clipboard.trackKind;
				let lane = targetTrackId
					? next.tracks.find(
							(track) => track.id === targetTrackId && track.kind === kind,
						)
					: undefined;
				if (!lane) {
					lane = next.tracks.find((track) => track.kind === kind);
				}
				if (!lane) {
					lane = trackFor(next, kind);
				}
				if (lane.locked) return;
				kind = lane.kind;
				const clip = cloneClip(clipboard.clip);
				clip.id = id;
				clip.start_ms = Math.max(0, atMs);
				if (overlaps(lane, clip.start_ms, clip.duration_ms)) {
					clip.start_ms = endOf(lane);
				}
				clampClipFields(clip);
				lane.clips.push(clip);
				created = true;
			});
			return created ? id : null;
		},
		[clipboard, commit],
	);

	const duplicateClip = useCallback(
		(clipId: string): string | null => {
			const current = docRef.current;
			if (!current) return null;
			const found = findClipTrack(current, clipId);
			if (!found || found.track.locked) return null;
			const id = newClipId();
			commit((next) => {
				const track = next.tracks.find((item) => item.id === found.track.id);
				if (!track || track.locked) return;
				const original = track.clips.find((clip) => clip.id === clipId);
				if (!original) return;
				const copy = cloneClip(original);
				copy.id = id;
				copy.start_ms = original.start_ms + original.duration_ms;
				if (overlaps(track, copy.start_ms, copy.duration_ms)) {
					copy.start_ms = endOf(track);
				}
				clampClipFields(copy);
				track.clips.push(copy);
			});
			return id;
		},
		[commit],
	);

	const rippleDelete = useCallback(
		(clipId: string) => {
			commit((next) => {
				for (const track of next.tracks) {
					if (track.locked) continue;
					const index = track.clips.findIndex((clip) => clip.id === clipId);
					if (index < 0) continue;
					const [removed] = track.clips.splice(index, 1);
					const end = removed.start_ms + removed.duration_ms;
					track.clips = track.clips.map((clip) =>
						clip.start_ms >= end
							? {
									...clip,
									start_ms: Math.max(0, clip.start_ms - removed.duration_ms),
								}
							: clip,
					);
					return;
				}
			});
		},
		[commit],
	);

	const moveClipToTrack = useCallback(
		(clipId: string, targetTrackId: string): boolean => {
			const current = docRef.current;
			if (!current) return false;
			const found = findClipTrack(current, clipId);
			const target = current.tracks.find((track) => track.id === targetTrackId);
			if (!found || !target || target.kind !== found.track.kind) return false;
			if (found.track.locked || target.locked) return false;
			if (found.track.id === target.id) return false;
			if (overlaps(target, found.clip.start_ms, found.clip.duration_ms)) {
				return false;
			}
			commit((next) => {
				const sourceTrack = next.tracks.find(
					(track) => track.id === found.track.id,
				);
				const targetTrack = next.tracks.find(
					(track) => track.id === targetTrackId,
				);
				if (!sourceTrack || !targetTrack) return;
				const index = sourceTrack.clips.findIndex((clip) => clip.id === clipId);
				if (index < 0) return;
				const [clip] = sourceTrack.clips.splice(index, 1);
				targetTrack.clips.push(clip);
			});
			return true;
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
		rippleDelete,
		updateClip,
		updateTrack,
		copyClip,
		pasteClip,
		duplicateClip,
		moveClipToTrack,
		clipboardReady: clipboard !== null,
		splitAt,
		durationMs,
	};
}
