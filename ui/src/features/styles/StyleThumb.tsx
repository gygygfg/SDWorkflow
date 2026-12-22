import { stylesApi } from "../../shared/api/styles";
import type { StyleCard } from "../../shared/api/types";

export function isPortraitStyle(card: StyleCard): boolean {
	return card.aspect.includes("9:16") && !card.aspect.includes("16:9");
}

export function StyleThumb({
	card,
	className,
	alt,
}: {
	card: StyleCard;
	className: string;
	alt?: string;
}) {
	const assetId = card.thumbnail_asset_id;
	const hasImage = Boolean(assetId || card.has_frame);
	const classes = [
		className,
		isPortraitStyle(card) ? "style-thumb-portrait" : "",
		hasImage ? "" : "style-thumb-empty",
	]
		.filter(Boolean)
		.join(" ");
	if (assetId) {
		return (
			<img
				className={classes}
				src={`/api/v1/assets/${encodeURIComponent(assetId)}/thumb?w=320`}
				alt={alt ?? card.name}
				loading="lazy"
			/>
		);
	}
	if (card.has_frame) {
		return (
			<img
				className={classes}
				src={stylesApi.frameUrl(card.id)}
				alt={alt ?? card.name}
				loading="lazy"
			/>
		);
	}
	return (
		<span className={classes} aria-hidden="true">
			暂无真实图
		</span>
	);
}
