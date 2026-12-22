import type { BlockoutScene } from "../../shared/api/types";

export type CameraPose = {
	position: [number, number, number];
	target: [number, number, number];
	fov: number;
};

type AnimationKey = {
	time_s: number;
	position: number[];
	target: number[];
	fov?: number | null;
};

export type BlockoutCameraKey = AnimationKey;

function keys(scene: BlockoutScene): AnimationKey[] {
	const anim = scene.anim;
	if (!anim?.keys?.length) return [];
	return [...(anim.keys as AnimationKey[])].sort(
		(left, right) => left.time_s - right.time_s,
	);
}

export function cameraKeys(scene: BlockoutScene): BlockoutCameraKey[] {
	return keys(scene).map((key) => ({
		time_s: key.time_s,
		position: vec(key.position, [5, 4, 8]),
		target: vec(key.target, [0, 1, 0]),
		fov: key.fov ?? scene.camera?.fov ?? 45,
	}));
}

export function hasAnimation(scene: BlockoutScene): boolean {
	return keys(scene).length > 0;
}

export function animationDuration(scene: BlockoutScene): number {
	const list = keys(scene);
	return list.length ? Math.max(0, list[list.length - 1].time_s) : 0;
}

export function animationFps(scene: BlockoutScene): number {
	return scene.anim?.fps ?? 24;
}

function vec(values: number[] | undefined, fallback: [number, number, number]) {
	const [x, y, z] = values ?? [];
	return [
		Number.isFinite(x) ? x : fallback[0],
		Number.isFinite(y) ? y : fallback[1],
		Number.isFinite(z) ? z : fallback[2],
	] as [number, number, number];
}

function lerp(a: number, b: number, t: number): number {
	return a + (b - a) * t;
}

export function cameraAt(
	scene: BlockoutScene,
	time: number,
): CameraPose | null {
	const list = keys(scene);
	if (!list.length) return null;
	const baseFov = scene.camera?.fov ?? 45;
	const poseOf = (key: AnimationKey): CameraPose => ({
		position: vec(key.position, [5, 4, 8]),
		target: vec(key.target, [0, 1, 0]),
		fov: key.fov ?? baseFov,
	});
	if (list.length === 1 || time <= list[0].time_s) {
		return poseOf(list[0]);
	}
	const last = list[list.length - 1];
	if (time >= last.time_s) return poseOf(last);
	for (let index = 1; index < list.length; index += 1) {
		const b = list[index];
		if (time <= b.time_s) {
			const a = list[index - 1];
			const span = b.time_s - a.time_s;
			const t = span <= 0 ? 0 : (time - a.time_s) / span;
			const pa = poseOf(a);
			const pb = poseOf(b);
			return {
				position: [
					lerp(pa.position[0], pb.position[0], t),
					lerp(pa.position[1], pb.position[1], t),
					lerp(pa.position[2], pb.position[2], t),
				],
				target: [
					lerp(pa.target[0], pb.target[0], t),
					lerp(pa.target[1], pb.target[1], t),
					lerp(pa.target[2], pb.target[2], t),
				],
				fov: lerp(pa.fov, pb.fov, t),
			};
		}
	}
	return poseOf(last);
}

export function keyframePoses(
	scene: BlockoutScene,
): Array<{ time: number; pose: CameraPose }> {
	const list = keys(scene);
	return list.map((key) => ({
		time: key.time_s,
		pose: cameraAt(scene, key.time_s) as CameraPose,
	}));
}

/**
 * 按 fps 采样运镜；帧数太多时等距抽稀，最多 `maxFrames` 张。
 */
export function sampleTimes(
	scene: BlockoutScene,
	fps: number,
	maxFrames: number,
): number[] {
	const duration = animationDuration(scene);
	if (duration <= 0) {
		return [0];
	}
	const safeFps = Math.max(1, Math.min(30, Math.round(fps)));
	const total = Math.floor(duration * safeFps) + 1;
	const limit = Math.max(2, maxFrames);
	if (total <= limit) {
		return Array.from({ length: total }, (_, index) => index / safeFps).filter(
			(time) => time <= duration + 1e-6,
		);
	}
	return Array.from({ length: limit }, (_, index) => {
		return (duration * index) / (limit - 1);
	});
}
