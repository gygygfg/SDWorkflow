import type React from "react";
import { isExternalFileDrag } from "../../shared/dnd";

export function setAssetDragData(
	event: React.DragEvent<HTMLElement>,
	asset: { id: string; kind: string; rel_path: string },
	dragImage?: Element | null,
) {
	event.dataTransfer.setData("text/asset-id", asset.id);
	event.dataTransfer.setData("text/asset-kind", asset.kind);
	event.dataTransfer.setData(
		"text/asset-name",
		asset.rel_path.split(/[\\/]/).pop() || asset.id,
	);
	event.dataTransfer.setData("application/x-sdw-internal", "asset");
	event.dataTransfer.effectAllowed = "copy";
	if (dragImage instanceof HTMLElement) {
		const rect = dragImage.getBoundingClientRect();
		event.dataTransfer.setDragImage(
			dragImage,
			rect.width / 2,
			rect.height / 2,
		);
	}
}

export function assetDragOver(
	event: React.DragEvent<HTMLElement>,
	setDragging: (value: boolean) => void,
) {
	if (!isExternalFileDrag(event.dataTransfer)) return;
	event.preventDefault();
	if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
	setDragging(true);
}

export function assetDragLeave(
	event: React.DragEvent<HTMLElement>,
	setDragging: (value: boolean) => void,
) {
	const next = event.relatedTarget as Node | null;
	if (!next || !event.currentTarget.contains(next)) setDragging(false);
}

export function assetDropFiles(
	event: React.DragEvent<HTMLElement>,
	setDragging: (value: boolean) => void,
	onFiles: (files: File[]) => void,
) {
	if (!isExternalFileDrag(event.dataTransfer)) return;
	event.preventDefault();
	setDragging(false);
	const files = Array.from(event.dataTransfer.files ?? []);
	if (files.length > 0) onFiles(files);
}
