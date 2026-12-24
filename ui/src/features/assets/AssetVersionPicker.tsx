import { useQuery } from "@tanstack/react-query";
import { useEffect, useMemo } from "react";

import { assetsApi } from "../../shared/api/projects";
import type { Asset } from "../../shared/api/types";

export type VersionAsset = Asset;

export function useAssetVersions(asset: VersionAsset | null | undefined) {
	const query = useQuery({
		queryKey: ["asset-versions", asset?.slot_id ?? asset?.id],
		enabled: !!asset,
		queryFn: () => assetsApi.versions((asset as VersionAsset).id),
	});
	const versions: VersionAsset[] = useMemo(() => {
		const loaded = query.data?.data ?? [];
		if (loaded.length > 0) return loaded;
		return asset ? [asset] : [];
	}, [asset, query.data]);
	return {
		versions,
		ready: query.isSuccess || query.isError,
		loading: query.isLoading,
	};
}

/** 选定版本；未指定时默认使用列表最后一项。 */
export function useSelectedAssetVersion(
	asset: VersionAsset | null | undefined,
	selectedId?: string | null,
	onSelectLatest?: (assetId: string) => void,
) {
	const result = useAssetVersions(asset);
	const selected =
		result.versions.find((item) => item.id === selectedId) ??
		(result.ready
			? result.versions[result.versions.length - 1]
			: undefined) ??
		asset ??
		null;

	useEffect(() => {
		if (!result.ready || result.versions.length === 0) return;
		if (selectedId && result.versions.some((item) => item.id === selectedId)) {
			return;
		}
		const latest = result.versions[result.versions.length - 1];
		if (latest && latest.id !== selectedId) {
			onSelectLatest?.(latest.id);
		}
	}, [onSelectLatest, result.ready, result.versions, selectedId]);

	return { ...result, selected };
}

export function AssetVersionPicker({
	versions,
	selectedId,
	onSelect,
	testId = "asset-version-picker",
}: {
	versions: VersionAsset[];
	selectedId: string | null | undefined;
	onSelect: (assetId: string) => void;
	testId?: string;
}) {
	if (versions.length === 0) return null;
	return (
		<div
			className="asset-version-picker"
			role="group"
			aria-label="素材版本"
			data-testid={testId}
		>
			<span className="muted">版本</span>
			{versions.map((version, index) => {
				const active = version.id === selectedId;
				return (
					<button
						type="button"
						key={version.id}
						className={active ? "on" : ""}
						aria-pressed={active}
						data-testid={`${testId}-v${index + 1}`}
						onClick={() => onSelect(version.id)}
					>
						V{index + 1}
					</button>
				);
			})}
		</div>
	);
}
