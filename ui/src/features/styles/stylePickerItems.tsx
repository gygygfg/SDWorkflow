import type { StyleCard } from "../../shared/api/types";
import type { ResourcePickerItem } from "../resources/ResourcePickerDialog";
import { StyleThumb } from "./StyleThumb";
import { styleFamilyLabel } from "./styleFamilies";

export function stylePickerItems(cards: StyleCard[]): ResourcePickerItem[] {
	return cards.map((card) => ({
		id: card.id,
		name: card.name,
		description: card.summary,
		meta: styleFamilyLabel(card.family),
		visual: <StyleThumb card={card} className="resource-picker-thumb" />,
	}));
}

export function SelectedStyleCard({
	card,
	emptyText,
}: {
	card: StyleCard | undefined;
	emptyText: string;
}) {
	if (!card) return <span className="muted">{emptyText}</span>;
	return (
		<div className="resource-selection-current">
			<StyleThumb card={card} className="resource-selection-thumb" />
			<div>
				<strong>{card.name}</strong>
				<span>{card.summary || "已绑定风格卡"}</span>
			</div>
		</div>
	);
}
