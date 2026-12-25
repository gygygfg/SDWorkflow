export const STYLE_FAMILIES = [
	{ code: "film", label: "写实影像" },
	{ code: "chinese", label: "国风传统" },
	{ code: "anime", label: "二次元动漫" },
	{ code: "sci_fi", label: "科幻潮流未来" },
	{ code: "painting", label: "手绘绘画艺术" },
	{ code: "craft_3d", label: "立体手工定格" },
	{ code: "retro_print", label: "印刷复古介质" },
	{ code: "graphic", label: "极简图形信息" },
	{ code: "experimental", label: "混合实验先锋" },
] as const;

export type StyleFamilyCode = (typeof STYLE_FAMILIES)[number]["code"];

const IMAGE_FLASH = "ark:doubao-seedream-5-0-flash-260915";
const IMAGE_PRO = "ark:doubao-seedream-5-0-pro-260628";
const IMAGE_55 = "ark:doubao-seedream-5-5-261028";
const IMAGE_40 = "ark:doubao-seedream-4-0-20260415";
const VIDEO_25 = "ark:doubao-seedance-2-5-260628";
const VIDEO_STD = "ark:doubao-seedance-2-0-260128";
const VIDEO_FAST = "ark:doubao-seedance-2-0-fast-260128";
const VIDEO_H3 = "minimax:MiniMax-H3";
const VIDEO_HAILUO_FAST = "minimax:MiniMax-Hailuo-2.3-Fast";

const FAMILY_LABELS = new Map(
	STYLE_FAMILIES.map((family) => [family.code, family.label]),
);

export function canonicalStyleFamily(
	value: string | null | undefined,
): StyleFamilyCode | null {
	const normalized = (value ?? "")
		.trim()
		.toLowerCase()
		.replace(/[-\s]+/g, "_");
	if (!normalized) return null;
	if (normalized === "drama") return "film";
	if (normalized === "mg") return "graphic";
	const labelMatch = STYLE_FAMILIES.find(
		(family) => family.label === (value ?? "").trim(),
	);
	if (labelMatch) return labelMatch.code;
	return FAMILY_LABELS.has(normalized as StyleFamilyCode)
		? (normalized as StyleFamilyCode)
		: null;
}

export function styleFamilyLabel(value: string | null | undefined): string {
	const code = canonicalStyleFamily(value);
	return (code && FAMILY_LABELS.get(code)) || value?.trim() || "未分类";
}

export function defaultImageModelOrder(
	family: string | null | undefined,
): string[] {
	const code = canonicalStyleFamily(family) ?? "graphic";
	if (code === "film" || code === "sci_fi") {
		return [IMAGE_PRO, IMAGE_55, IMAGE_FLASH, IMAGE_40];
	}
	if (code === "anime") {
		return [IMAGE_55, IMAGE_PRO, IMAGE_40, IMAGE_FLASH];
	}
	if (code === "graphic") {
		return [IMAGE_FLASH, IMAGE_55, IMAGE_PRO, IMAGE_40];
	}
	return [IMAGE_55, IMAGE_PRO, IMAGE_FLASH, IMAGE_40];
}

export function defaultVideoModelOrder(
	family: string | null | undefined,
): string[] {
	const code = canonicalStyleFamily(family) ?? "graphic";
	if (code === "graphic") {
		return [VIDEO_FAST, VIDEO_HAILUO_FAST, VIDEO_STD, VIDEO_H3, VIDEO_25];
	}
	if (code === "anime" || code === "retro_print" || code === "experimental") {
		return [VIDEO_STD, VIDEO_25, VIDEO_H3, VIDEO_FAST, VIDEO_HAILUO_FAST];
	}
	return [VIDEO_25, VIDEO_STD, VIDEO_H3, VIDEO_FAST, VIDEO_HAILUO_FAST];
}
