import type React from "react";
import { isExternalFileDrag } from "../../shared/dnd";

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
