import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { assetsApi } from "../../shared/api/projects";

export function AssetLabels({
	assetId,
	compact = false,
}: {
	assetId: string;
	/** 卡片内只读展示；完整增删在详情抽屉里操作。 */
	compact?: boolean;
}) {
	const queryClient = useQueryClient();
	const [key, setKey] = useState("review");
	const [value, setValue] = useState("");

	const labels = useQuery({
		queryKey: ["asset-labels", assetId],
		queryFn: () => assetsApi.labels(assetId),
	});

	const invalidate = () => {
		void queryClient.invalidateQueries({ queryKey: ["asset-labels", assetId] });
		void queryClient.invalidateQueries({ queryKey: ["assets"] });
	};

	const add = useMutation({
		mutationFn: () => assetsApi.addLabel(assetId, key.trim(), value.trim()),
		onSuccess: () => {
			setValue("");
			invalidate();
		},
	});

	const remove = useMutation({
		mutationFn: (label: { key: string; value: string }) =>
			assetsApi.removeLabel(assetId, label.key, label.value),
		onSuccess: invalidate,
	});

	const error = add.error ?? remove.error;

	return (
		<div className={compact ? "asset-labels compact" : "asset-labels"}>
			<div className="label-chips">
				{labels.data?.data.map((label) => (
					<span className="label-chip" key={`${label.key}=${label.value}`}>
						{label.key}={label.value}
						{compact ? null : (
							<button
								type="button"
								className="chip-x"
								onClick={() =>
									remove.mutate({ key: label.key, value: label.value })
								}
								aria-label={`移除标签 ${label.key}=${label.value}`}
							>
								×
							</button>
						)}
					</span>
				))}
				{!compact && labels.data && labels.data.data.length === 0 ? (
					<span className="muted">无标签</span>
				) : null}
			</div>
			{compact ? null : (
				<form
					className="label-form"
					onSubmit={(event) => {
						event.preventDefault();
						add.mutate();
					}}
				>
					<input
						value={key}
						onChange={(event) => setKey(event.target.value)}
						placeholder="key"
						aria-label="标签 key"
					/>
					<input
						value={value}
						onChange={(event) => setValue(event.target.value)}
						placeholder="value"
						aria-label="标签 value"
					/>
					<button
						type="submit"
						className="ghost small"
						disabled={!key.trim() || !value.trim()}
					>
						加标签
					</button>
				</form>
			)}
			{!compact && error instanceof Error ? (
				<span className="form-error">{error.message}</span>
			) : null}
		</div>
	);
}
