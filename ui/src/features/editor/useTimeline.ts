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
import { must } from "../../shared/must";
import {
	createTimelineBranch,
	DEFAULT_CLIP_MS,
	endOf,
	invalidateAfterBranchSwitch,
	invalidateBranchList,
	saveTimelineDoc,
	switchTimelineBranch,
	trackFor,
} from "../timeline/timelineShared";

type ClipClipboard = {
	clip: TimelineClip;
	trackKind: TimelineTrack["kind"];
};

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
	clip.fade_in_ms = Math.min(
		clip.duration_ms,
		Math.max(0, clip.fade_in_ms ?? 0),
	);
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

function copyClipFromDoc(
	doc: TimelineDoc | null,
	clipId: string,
): ClipClipboard | null {
	if (!doc) return null;
	const found = findClipTrack(doc, clipId);
	if (!found) return null;
	return { clip: cloneClip(found.clip), trackKind: found.track.kind };
}

function isTimelineAsset(asset: Asset): boolean {
	return (
		asset.kind === "image" || asset.kind === "video" || asset.kind === "audio"
	);
}

function addAssetToDoc(
	next: TimelineDoc,
	asset: Asset,
	atMs: number,
	targetTrackId?: string,
) {
	if (!isTimelineAsset(asset)) return;
	const kind = asset.kind === "audio" ? "audio" : "video";
	const target =
		kind === "video" && targetTrackId
			? next.tracks.find(
					(item) => item.kind === "video" && item.id === targetTrackId,
				)
			: undefined;
	const lane = target ?? trackFor(next, kind);
	if (lane.locked) return;
	const start = overlaps(lane, atMs, DEFAULT_CLIP_MS) ? endOf(lane) : atMs;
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
}

function addTextToDoc(next: TimelineDoc, text: string, atMs: number) {
	const value = text.trim();
	if (!value) return;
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
}

function addTrackToDoc(next: TimelineDoc, kind: "video" | "audio") {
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
}

function removeClipFromDoc(next: TimelineDoc, clipId: string) {
	for (const track of next.tracks) {
		if (track.locked) continue;
		track.clips = track.clips.filter((clip) => clip.id !== clipId);
	}
}

function updateClipInDoc(
	next: TimelineDoc,
	clipId: string,
	patch: Partial<TimelineClip>,
) {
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
}

function splitClipInDoc(next: TimelineDoc, clipId: string, atMs: number) {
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
					(clip.source_in_ms ?? 0) + (atMs - clip.start_ms) * (clip.speed ?? 1),
				),
			),
			fade_in_ms: 0,
		};
		clampClipFields(right);
		track.clips.splice(index, 1, left, right);
		return;
	}
}

function updateTrackInDoc(
	next: TimelineDoc,
	trackId: string,
	patch: Partial<Pick<TimelineTrack, "muted" | "locked" | "hidden">>,
) {
	const track = next.tracks.find((item) => item.id === trackId);
	if (!track) return;
	Object.assign(track, patch);
}

function pasteClipIntoDoc(
	next: TimelineDoc,
	clipboard: ClipClipboard,
	atMs: number,
	targetTrackId: string | undefined,
	id: string,
): boolean {
	let kind = clipboard.trackKind;
	let lane = targetTrackId
		? next.tracks.find(
				(track) => track.id === targetTrackId && track.kind === kind,
			)
		: undefined;
	if (!lane) lane = next.tracks.find((track) => track.kind === kind);
	if (!lane) lane = trackFor(next, kind);
	if (lane.locked) return false;
	kind = lane.kind;
	const clip = cloneClip(clipboard.clip);
	clip.id = id;
	clip.start_ms = Math.max(0, atMs);
	if (overlaps(lane, clip.start_ms, clip.duration_ms)) {
		clip.start_ms = endOf(lane);
	}
	clampClipFields(clip);
	lane.clips.push(clip);
	return true;
}

function duplicateClipInDoc(
	next: TimelineDoc,
	sourceTrackId: string,
	clipId: string,
	id: string,
) {
	const track = next.tracks.find((item) => item.id === sourceTrackId);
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
}

function rippleDeleteInDoc(next: TimelineDoc, clipId: string) {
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
}

function canMoveClip(
	doc: TimelineDoc | null,
	clipId: string,
	targetTrackId: string,
): boolean {
	if (!doc) return false;
	const found = findClipTrack(doc, clipId);
	const target = doc.tracks.find((track) => track.id === targetTrackId);
	if (!found || !target || target.kind !== found.track.kind) return false;
	if (found.track.locked || target.locked) return false;
	if (found.track.id === target.id) return false;
	return !overlaps(target, found.clip.start_ms, found.clip.duration_ms);
}

function moveClipInDoc(
	next: TimelineDoc,
	sourceTrackId: string,
	clipId: string,
	targetTrackId: string,
) {
	const sourceTrack = next.tracks.find((track) => track.id === sourceTrackId);
	const targetTrack = next.tracks.find((track) => track.id === targetTrackId);
	if (!sourceTrack || !targetTrack) return;
	const index = sourceTrack.clips.findIndex((clip) => clip.id === clipId);
	if (index < 0) return;
	const [clip] = sourceTrack.clips.splice(index, 1);
	targetTrack.clips.push(clip);
}

function timelineDuration(doc: TimelineDoc | null): number {
	if (!doc) return 6000;
	let end = 0;
	for (const track of doc.tracks) end = Math.max(end, endOf(track));
	return Math.max(6000, end);
}

function runTimelineAction(
	record: boolean,
	commit: (fn: (next: TimelineDoc) => void) => void,
	mutate: (fn: (next: TimelineDoc) => void) => void,
	fn: (next: TimelineDoc) => void,
) {
	if (record) commit(fn);
	else mutate(fn);
}

function useTimelineHistory(
	docRef: React.MutableRefObject<TimelineDoc | null>,
	setDoc: (doc: TimelineDoc | null) => void,
) {
	const [undo, setUndo] = useState<TimelineDoc[]>([]);
	const [redo, setRedo] = useState<TimelineDoc[]>([]);

	const mutate = useCallback(
		(fn: (next: TimelineDoc) => void) => {
			const current = docRef.current;
			if (!current) return;
			const next = cloneDoc(current);
			fn(next);
			docRef.current = next;
			setDoc(next);
		},
		[docRef, setDoc],
	);

	const snapshot = useCallback(() => {
		const current = docRef.current;
		if (!current) return;
		setUndo((stack) => [...stack.slice(-49), cloneDoc(current)]);
		setRedo([]);
	}, [docRef]);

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
			if (current) {
				setRedo((redoStack) => [...redoStack.slice(-49), cloneDoc(current)]);
			}
			docRef.current = cloneDoc(previous);
			setDoc(docRef.current);
			return stack.slice(0, -1);
		});
	}, [docRef, setDoc]);

	const redoOnce = useCallback(() => {
		setRedo((stack) => {
			if (stack.length === 0) return stack;
			const next = stack[stack.length - 1];
			const current = docRef.current;
			if (current) {
				setUndo((undoStack) => [...undoStack.slice(-49), cloneDoc(current)]);
			}
			docRef.current = cloneDoc(next);
			setDoc(docRef.current);
			return stack.slice(0, -1);
		});
	}, [docRef, setDoc]);

	return {
		undo,
		redo,
		setUndo,
		setRedo,
		mutate,
		snapshot,
		commit,
		undoOnce,
		redoOnce,
	};
}

function useTimelineMutations({
	projectId,
	branchId,
	branchName,
	setBranchName,
	setDoc,
	docRef,
	doc,
	revision,
	dirty,
	queryClient,
}: {
	projectId: string | null;
	branchId?: string;
	branchName: string;
	setBranchName: (name: string) => void;
	setDoc: (doc: TimelineDoc | null) => void;
	docRef: React.MutableRefObject<TimelineDoc | null>;
	doc: TimelineDoc | null;
	revision: number;
	dirty: boolean;
	queryClient: ReturnType<typeof useQueryClient>;
}) {
	const save = useMutation({
		mutationFn: () => {
			if (!doc || !projectId || !branchId) {
				throw new Error("时间轴还没有加载完成");
			}
			return saveTimelineDoc(projectId, branchId, doc, revision);
		},
		onMutate: () => ({
			doc: doc ? cloneDoc(doc) : null,
			branchId,
		}),
		onSuccess: (result, _variables, context) => {
			if (projectId && context?.branchId) {
				queryClient.setQueryData(
					["timeline", projectId, context.branchId],
					result,
				);
				void queryClient.invalidateQueries({
					queryKey: ["export-check", projectId],
				});
			}
			const latest = docRef.current;
			if (
				context?.branchId === branchId &&
				latest &&
				context.doc &&
				JSON.stringify(latest) === JSON.stringify(context.doc)
			) {
				const saved = cloneDoc(result.data.doc);
				docRef.current = saved;
				setDoc(saved);
			}
		},
	});
	const switchBranch = useMutation({
		mutationFn: (target: string) =>
			switchTimelineBranch(must(projectId), target),
		onSuccess: () => {
			setDoc(null);
			if (projectId) invalidateAfterBranchSwitch(queryClient, projectId);
		},
	});
	const createBranch = useMutation({
		mutationFn: () =>
			createTimelineBranch(must(projectId), branchName, branchId),
		onSuccess: () => {
			setBranchName("");
			if (projectId) invalidateBranchList(queryClient, projectId);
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

	return { save, switchBranch, createBranch, requestSwitch };
}
type TimelineCommit = ReturnType<typeof useTimelineHistory>["commit"];
type TimelineMutate = ReturnType<typeof useTimelineHistory>["mutate"];

function useTimelineDocActions(commit: TimelineCommit) {
	const addAsset = useCallback(
		(asset: Asset, atMs: number, targetTrackId?: string) => {
			commit((next) => addAssetToDoc(next, asset, atMs, targetTrackId));
		},
		[commit],
	);
	const addText = useCallback(
		(text: string, atMs: number) => {
			commit((next) => addTextToDoc(next, text, atMs));
		},
		[commit],
	);
	const addTrack = useCallback(
		(kind: "video" | "audio") => {
			commit((next) => addTrackToDoc(next, kind));
		},
		[commit],
	);
	const removeClip = useCallback(
		(clipId: string) => {
			commit((next) => removeClipFromDoc(next, clipId));
		},
		[commit],
	);
	const splitAt = useCallback(
		(clipId: string, atMs: number) => {
			commit((next) => splitClipInDoc(next, clipId, atMs));
		},
		[commit],
	);
	const rippleDelete = useCallback(
		(clipId: string) => {
			commit((next) => rippleDeleteInDoc(next, clipId));
		},
		[commit],
	);
	return { addAsset, addText, addTrack, removeClip, splitAt, rippleDelete };
}

function useTimelineClipActions({
	commit,
	mutate,
	docRef,
	clipboard,
	setClipboard,
}: {
	commit: TimelineCommit;
	mutate: TimelineMutate;
	docRef: React.MutableRefObject<TimelineDoc | null>;
	clipboard: ClipClipboard | null;
	setClipboard: (clipboard: ClipClipboard | null) => void;
}) {
	const updateClip = useCallback(
		(clipId: string, patch: Partial<TimelineClip>, record = true) => {
			runTimelineAction(record, commit, mutate, (next) =>
				updateClipInDoc(next, clipId, patch),
			);
		},
		[commit, mutate],
	);
	const updateTrack = useCallback(
		(
			trackId: string,
			patch: Partial<Pick<TimelineTrack, "muted" | "locked" | "hidden">>,
			record = true,
		) => {
			runTimelineAction(record, commit, mutate, (next) =>
				updateTrackInDoc(next, trackId, patch),
			);
		},
		[commit, mutate],
	);
	const copyClip = useCallback(
		(clipId: string) => {
			const copied = copyClipFromDoc(docRef.current, clipId);
			if (copied) setClipboard(copied);
		},
		[docRef, setClipboard],
	);
	const pasteClip = useCallback(
		(atMs: number, targetTrackId?: string): string | null => {
			if (!clipboard || !docRef.current) return null;
			const id = newClipId();
			let created = false;
			commit((next) => {
				created = pasteClipIntoDoc(next, clipboard, atMs, targetTrackId, id);
			});
			return created ? id : null;
		},
		[clipboard, commit, docRef],
	);
	const duplicateClip = useCallback(
		(clipId: string): string | null => {
			const current = docRef.current;
			if (!current) return null;
			const found = findClipTrack(current, clipId);
			if (!found || found.track.locked) return null;
			const id = newClipId();
			commit((next) => duplicateClipInDoc(next, found.track.id, clipId, id));
			return id;
		},
		[commit, docRef],
	);
	const moveClipToTrack = useCallback(
		(clipId: string, targetTrackId: string): boolean => {
			const current = docRef.current;
			if (!canMoveClip(current, clipId, targetTrackId)) return false;
			const found = current ? findClipTrack(current, clipId) : null;
			if (!found) return false;
			commit((next) =>
				moveClipInDoc(next, found.track.id, clipId, targetTrackId),
			);
			return true;
		},
		[commit, docRef],
	);
	return {
		updateClip,
		updateTrack,
		copyClip,
		pasteClip,
		duplicateClip,
		moveClipToTrack,
	};
}

export function useTimeline(projectId: string | null) {
	const queryClient = useQueryClient();
	const [doc, setDoc] = useState<TimelineDoc | null>(null);
	const [failedSaveSignature, setFailedSaveSignature] = useState<string | null>(
		null,
	);
	const [branchName, setBranchName] = useState("");
	const [clipboard, setClipboard] = useState<ClipClipboard | null>(null);
	const docRef = useRef<TimelineDoc | null>(null);
	const lastServerDocRef = useRef<TimelineDoc | null>(null);
	docRef.current = doc;

	const branches = useQuery({
		queryKey: ["branches", projectId],
		enabled: !!projectId,
		queryFn: () => branchesApi.list(must(projectId)),
	});
	const currentBranch = branches.data?.data.find((branch) => branch.is_current);
	const branchId = currentBranch?.id;
	const timeline = useQuery({
		queryKey: ["timeline", projectId, branchId],
		enabled: !!projectId && !!branchId,
		queryFn: () => timelineApi.get(must(projectId), must(branchId)),
	});

	const history = useTimelineHistory(docRef, setDoc);
	const { commit, mutate, snapshot } = history;

	useEffect(() => {
		void projectId;
		void branchId;
		setDoc(null);
		docRef.current = null;
		lastServerDocRef.current = null;
		setFailedSaveSignature(null);
		history.setUndo([]);
		history.setRedo([]);
	}, [projectId, branchId, history.setUndo, history.setRedo]);

	useEffect(() => {
		if (!timeline.data) return;
		const serverDoc = cloneDoc(timeline.data.data.doc);
		const current = docRef.current;
		const previousServer = lastServerDocRef.current;
		const untouched =
			!current ||
			(previousServer !== null &&
				JSON.stringify(current) === JSON.stringify(previousServer));
		if (untouched) {
			docRef.current = serverDoc;
			setDoc(serverDoc);
		}
		lastServerDocRef.current = serverDoc;
	}, [timeline.data]);

	const revision = timeline.data?.data.revision ?? 0;
	const dirty =
		!!doc &&
		!!timeline.data &&
		JSON.stringify(doc) !== JSON.stringify(timeline.data.data.doc);

	const mutations = useTimelineMutations({
		projectId,
		branchId,
		branchName,
		setBranchName,
		setDoc,
		docRef,
		doc,
		revision,
		dirty,
		queryClient,
	});

	const saveSignature = doc && branchId ? JSON.stringify(doc) : "";
	const saveNow = mutations.save.mutate;
	const savePending = mutations.save.isPending;
	useEffect(() => {
		if (
			!doc ||
			!branchId ||
			!dirty ||
			savePending ||
			failedSaveSignature === saveSignature
		) {
			return;
		}
		const timer = window.setTimeout(() => {
			saveNow(undefined, {
				onSuccess: () => setFailedSaveSignature(null),
				onError: () => setFailedSaveSignature(saveSignature),
			});
		}, 700);
		return () => window.clearTimeout(timer);
	}, [
		branchId,
		doc,
		dirty,
		failedSaveSignature,
		saveSignature,
		saveNow,
		savePending,
	]);

	const docActions = useTimelineDocActions(commit);
	const clipActions = useTimelineClipActions({
		commit,
		mutate,
		docRef,
		clipboard,
		setClipboard,
	});

	const durationMs = useMemo(() => timelineDuration(doc), [doc]);

	return {
		doc,
		setDoc,
		mutate,
		snapshot,
		commit,
		undo: history.undoOnce,
		redo: history.redoOnce,
		canUndo: history.undo.length > 0,
		canRedo: history.redo.length > 0,
		branches: branches.data?.data ?? [],
		currentBranch,
		branchId,
		branchName,
		setBranchName,
		requestSwitch: mutations.requestSwitch,
		createBranch: mutations.createBranch,
		switchBranch: mutations.switchBranch,
		timeline,
		revision,
		dirty,
		save: mutations.save,
		...docActions,
		...clipActions,
		clipboardReady: clipboard !== null,
		durationMs,
	};
}
