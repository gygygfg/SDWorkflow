export type BatchReviewAction = "approve" | "reject" | "rework";

/** 批量通过和打回直接提交，不再要求填写原因。 */
export function promptReviewNote(action: BatchReviewAction): string | null {
	return action === "approve" || action === "reject" ? "" : null;
}
