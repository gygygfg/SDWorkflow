import { useQuery } from "@tanstack/react-query";

import { assetsApi } from "../../shared/api/projects";

export function AssetLabels({
	assetId,
	compact = false,
}: {
	assetId: string;
	/** 卡片内紧凑展示，不显示空状态。 */
	compact?: boolean;
}) {
	const labels = useQuery({
		queryKey: ["asset-labels", assetId],
		queryFn: () => assetsApi.labels(assetId),
	});

	return (
		<div className={compact ? "asset-labels compact" : "asset-labels"}>
			<div className="label-chips">
				{labels.data?.data.map((label) => (
					<span className="label-chip" key={`${label.key}=${label.value}`}>
						{label.key}={label.value}
					</span>
				))}
				{!compact && labels.data && labels.data.data.length === 0 ? (
					<span className="muted">无标签</span>
				) : null}
			</div>
		</div>
	);
}
