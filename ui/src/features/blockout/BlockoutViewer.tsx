import { forwardRef, useEffect, useImperativeHandle, useRef } from "react";
import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";

import type { BlockoutScene } from "../../shared/api/types";
import { type CameraPose, cameraAt } from "./animation";

const DEG = Math.PI / 180;

export type BlockoutChannel = "rgb" | "depth" | "normal";

export type BlockoutViewerHandle = {
	renderPng: (options: {
		width: number;
		height: number;
		channel: BlockoutChannel;
		pose?: CameraPose;
	}) => Promise<Blob>;
	getPose: () => CameraPose | null;
	setPose: (pose: CameraPose) => void;
};

type CaptureOptions = {
	width: number;
	height: number;
	channel: BlockoutChannel;
	pose?: CameraPose;
};

export const BlockoutViewer = forwardRef<
	BlockoutViewerHandle,
	{
		scene: BlockoutScene;
		previewTime?: number | null;
		followCamera?: boolean;
	}
>(function BlockoutViewer(
	{ scene, previewTime = null, followCamera = false },
	ref,
) {
	const mountRef = useRef<HTMLDivElement>(null);
	const captureRef = useRef<
		((options: CaptureOptions) => Promise<Blob>) | null
	>(null);
	const applyPoseRef = useRef<((pose: CameraPose) => void) | null>(null);
	const setPoseRef = useRef<((pose: CameraPose) => void) | null>(null);
	const getPoseRef = useRef<(() => CameraPose) | null>(null);
	const applyingPoseRef = useRef(false);
	const freePoseRef = useRef<CameraPose | null>(null);
	const controlsRef = useRef<OrbitControls | null>(null);
	const followModeRef = useRef(false);

	useImperativeHandle(
		ref,
		() => ({
			renderPng: (options) => {
				const capture = captureRef.current;
				if (!capture) {
					return Promise.reject(new Error("预览还没准备好"));
				}
				return capture(options);
			},
			getPose: () => getPoseRef.current?.() ?? null,
			setPose: (pose) => setPoseRef.current?.(pose),
		}),
		[],
	);

	useEffect(() => {
		const mount = mountRef.current;
		if (!mount) return;

		const renderer = new THREE.WebGLRenderer({
			antialias: true,
			preserveDrawingBuffer: true,
		});
		renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
		renderer.setSize(mount.clientWidth || 640, mount.clientHeight || 360);
		mount.appendChild(renderer.domElement);

		const view = new THREE.Scene();
		view.background = new THREE.Color("#0b0e12");
		const baseBackground = view.background;

		const camera = new THREE.PerspectiveCamera(
			scene.camera?.fov || 45,
			1,
			0.1,
			2000,
		);
		camera.position.set(
			...((scene.camera?.position ?? [5, 4, 8]) as [number, number, number]),
		);
		const controls = new OrbitControls(camera, renderer.domElement);
		controls.target.set(
			...((scene.camera?.target ?? [0, 1, 0]) as [number, number, number]),
		);
		controls.enableDamping = true;
		controls.enableZoom = false;
		controls.update();
		controlsRef.current = controls;

		const readPose = (): CameraPose => ({
			position: [camera.position.x, camera.position.y, camera.position.z],
			target: [controls.target.x, controls.target.y, controls.target.z],
			fov: camera.fov,
		});
		freePoseRef.current = readPose();
		getPoseRef.current = readPose;

		const applyPose = (pose: CameraPose, rememberFree: boolean) => {
			applyingPoseRef.current = true;
			camera.position.set(...pose.position);
			controls.target.set(...pose.target);
			camera.fov = pose.fov;
			camera.updateProjectionMatrix();
			controls.update();
			if (rememberFree) freePoseRef.current = readPose();
			applyingPoseRef.current = false;
		};
		applyPoseRef.current = (pose) => applyPose(pose, false);
		setPoseRef.current = (pose) => applyPose(pose, true);

		const rememberFreePose = () => {
			if (!applyingPoseRef.current && controls.enabled) {
				freePoseRef.current = readPose();
			}
		};
		controls.addEventListener("change", rememberFreePose);

		const onWheel = (event: WheelEvent) => {
			event.preventDefault();
			const forward = controls.target.clone().sub(camera.position);
			if (forward.lengthSq() < 1e-8) return;
			forward.normalize();
			const delta = Math.max(-3, Math.min(3, -event.deltaY * 0.01));
			camera.position.addScaledVector(forward, delta);
			controls.target.addScaledVector(forward, delta);
			controls.update();
			if (controls.enabled) freePoseRef.current = readPose();
		};
		renderer.domElement.addEventListener("wheel", onWheel, {
			passive: false,
		});

		const grid = new THREE.GridHelper(40, 40, 0x334155, 0x1f2937);
		view.add(grid);
		view.add(new THREE.AmbientLight(0xffffff, 0.55));

		const lights = scene.lights?.length
			? scene.lights
			: [
					{
						position: [6, 10, 6] as [number, number, number],
						intensity: 1.2,
					},
				];
		for (const light of lights) {
			const directional = new THREE.DirectionalLight(
				light.color ? new THREE.Color(light.color) : 0xffffff,
				light.intensity ?? 1.2,
			);
			directional.position.set(
				...((light.position ?? [6, 10, 6]) as [number, number, number]),
			);
			view.add(directional);
		}

		const trash: Array<THREE.BufferGeometry | THREE.Material> = [];
		const edges: THREE.LineSegments[] = [];
		for (const item of scene.objects ?? []) {
			let geometry: THREE.BufferGeometry;
			const [sx, sy, sz] = item.size ?? [1, 1, 1];
			if (item.type === "plane") {
				geometry = new THREE.PlaneGeometry(sx, sz);
				geometry.rotateX(-Math.PI / 2);
			} else if (item.type === "cylinder") {
				geometry = new THREE.CylinderGeometry(sx / 2, sx / 2, sy, 24);
			} else {
				geometry = new THREE.BoxGeometry(sx, sy, sz);
			}
			const material = new THREE.MeshStandardMaterial({
				color: item.color ?? "#cbd5e1",
				roughness: 0.95,
				metalness: 0,
				flatShading: true,
			});
			const mesh = new THREE.Mesh(geometry, material);
			const [px, py, pz] = item.position ?? [0, 0, 0];
			const [rx, ry, rz] = item.rotation ?? [0, 0, 0];
			mesh.position.set(px, py, pz);
			mesh.rotation.set(rx * DEG, ry * DEG, rz * DEG);
			const edge = new THREE.LineSegments(
				new THREE.EdgesGeometry(geometry),
				new THREE.LineBasicMaterial({ color: 0x64748b }),
			);
			mesh.add(edge);
			view.add(mesh);
			edges.push(edge);
			trash.push(
				geometry,
				material,
				edge.geometry,
				edge.material as THREE.Material,
			);
		}

		const resize = () => {
			const width = mount.clientWidth || 640;
			const height = mount.clientHeight || 360;
			renderer.setSize(width, height);
			camera.aspect = width / height;
			camera.updateProjectionMatrix();
		};
		const observer = new ResizeObserver(resize);
		observer.observe(mount);
		resize();

		let frame = 0;
		const loop = () => {
			frame = requestAnimationFrame(loop);
			controls.update();
			renderer.render(view, camera);
		};
		loop();

		applyPoseRef.current = (pose) => {
			camera.position.set(...pose.position);
			controls.target.set(...pose.target);
			camera.fov = pose.fov;
			camera.updateProjectionMatrix();
			controls.update();
		};

		captureRef.current = (options) =>
			new Promise<Blob>((resolve, reject) => {
				const { width, height, channel, pose } = options;
				const previousSize = new THREE.Vector2();
				renderer.getSize(previousSize);
				const previousAspect = camera.aspect;
				const previousBackground = view.background;
				const previousOverride = view.overrideMaterial;
				const previousGrid = grid.visible;
				const previousEdges = edges.map((edge) => edge.visible);
				const previousPosition = camera.position.clone();
				const previousTarget = controls.target.clone();
				const previousFov = camera.fov;

				if (pose) {
					camera.position.set(...pose.position);
					controls.target.set(...pose.target);
					camera.fov = pose.fov;
				}

				if (channel === "rgb") {
					view.background = baseBackground;
					view.overrideMaterial = null;
					grid.visible = true;
				} else {
					view.background = new THREE.Color("#000000");
					view.overrideMaterial =
						channel === "depth"
							? new THREE.MeshDepthMaterial({
									depthPacking: THREE.BasicDepthPacking,
								})
							: new THREE.MeshNormalMaterial();
					grid.visible = false;
				}
				for (const edge of edges) edge.visible = channel === "rgb";

				renderer.setPixelRatio(1);
				renderer.setSize(width, height, false);
				camera.aspect = width / height;
				camera.updateProjectionMatrix();
				renderer.render(view, camera);
				renderer.domElement.toBlob((blob) => {
					renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
					renderer.setSize(previousSize.x, previousSize.y, false);
					camera.aspect = previousAspect;
					camera.updateProjectionMatrix();
					view.background = previousBackground;
					view.overrideMaterial = previousOverride;
					grid.visible = previousGrid;
					edges.forEach((edge, index) => {
						edge.visible = previousEdges[index];
					});
					camera.position.copy(previousPosition);
					controls.target.copy(previousTarget);
					camera.fov = previousFov;
					camera.updateProjectionMatrix();
					controls.update();
					renderer.render(view, camera);
					if (blob) {
						resolve(blob);
					} else {
						reject(new Error("浏览器没有生成图片"));
					}
				}, "image/png");
			});

		return () => {
			captureRef.current = null;
			applyPoseRef.current = null;
			setPoseRef.current = null;
			getPoseRef.current = null;
			controlsRef.current = null;
			cancelAnimationFrame(frame);
			observer.disconnect();
			renderer.domElement.removeEventListener("wheel", onWheel);
			controls.removeEventListener("change", rememberFreePose);
			controls.dispose();
			for (const item of trash) item.dispose();
			grid.geometry.dispose();
			(grid.material as THREE.Material).dispose();
			renderer.dispose();
			renderer.domElement.remove();
		};
	}, [scene]);

	useEffect(() => {
		const controls = controlsRef.current;
		if (!controls) return;
		const pose = followCamera
			? (cameraAt(scene, previewTime ?? 0) ?? cameraAt(scene, 0))
			: null;
		const active = pose !== null;
		const wasFollowing = followModeRef.current;
		followModeRef.current = active;
		controls.enabled = !active;
		if (pose) {
			applyPoseRef.current?.(pose);
		} else if (wasFollowing && freePoseRef.current) {
			applyPoseRef.current?.(freePoseRef.current);
		}
		controls.update();
	}, [followCamera, previewTime, scene]);

	return (
		<div
			className="blockout-viewer"
			data-testid="blockout-viewer"
			ref={mountRef}
		/>
	);
});
