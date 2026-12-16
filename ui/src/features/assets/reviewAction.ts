export type BatchReviewAction = "approve" | "reject" | "rework";

/** 批量审阅需要原因的动作返回原因；返回 null 表示用户取消。 */
export function promptReviewNote(action: BatchReviewAction): string | null {
	if (action === "approve") return "";
	const input = window.prompt(
		action === "reject" ? "批量打回原因" : "批量返工要求",
		"",
	);
	if (input === null || !input.trim()) return null;
	return input.trim();
}
