export type FilesMode = "project" | "exports";

export function FilesModeTabs({
	mode,
	onChange,
}: {
	mode: FilesMode;
	onChange: (mode: FilesMode) => void;
}) {
	return (
		<div className="files-mode-tabs" role="tablist" aria-label="文件视图">
			<button
				type="button"
				role="tab"
				aria-selected={mode === "project"}
				className={mode === "project" ? "on" : ""}
				data-testid="files-tab-project"
				onClick={() => onChange("project")}
			>
				工程
			</button>
			<button
				type="button"
				role="tab"
				aria-selected={mode === "exports"}
				className={mode === "exports" ? "on" : ""}
				data-testid="files-tab-exports"
				onClick={() => onChange("exports")}
			>
				导出
			</button>
		</div>
	);
}
