import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { assetsApi } from "../../shared/api/projects";
import type { Asset, ReviewAction } from "../../shared/api/types";
import { ReviewReworkDialog } from "./ReviewReworkDialog";

export function ReviewActions({
	asset,
	onVersionSelected,
}: {
	asset: Asset;
	onVersionSelected?: (assetId: string) => void;
}) {
	const queryClient = useQueryClient();
	const [reworkOpen, setReworkOpen] = useState(false);
	const assetId = asset.id;
	const review = useMutation({
		mutationFn: (input: {
			assetId?: string;
			action: ReviewAction;
			note: string;
			parameters?: Record<string, unknown>;
		}) =>
			assetsApi.review(
				input.assetId ?? assetId,
				input.action,
				input.note,
				input.parameters,
			),
		onSuccess: (_result, input) => {
			const targetId = input.assetId ?? assetId;
			setReworkOpen(false);
			void queryClient.invalidateQueries({ queryKey: ["assets"] });
			void queryClient.invalidateQueries({ queryKey: ["asset-versions"] });
			void queryClient.invalidateQueries({ queryKey: ["branch-assets"] });
			void queryClient.invalidateQueries({ queryKey: ["review-assets"] });
			void queryClient.invalidateQueries({ queryKey: ["review-summary"] });
			void queryClient.invalidateQueries({
				queryKey: ["asset-labels", targetId],
			});
			void queryClient.invalidateQueries({
				queryKey: ["asset-reviews", targetId],
			});
			void queryClient.invalidateQueries({ queryKey: ["export-check"] });
			if (input.action === "rework") {
				void queryClient.invalidateQueries({ queryKey: ["jobs"] });
				void queryClient.invalidateQueries({ queryKey: ["jobs-summary"] });
			}
		},
	});

	const act = (action: "approve" | "reject") => {
		review.mutate({ action, note: "" });
	};

	return (
		<span className="review-actions">
			{asset.review_state !== "approved" ? (
				<button
					type="button"
					className="ghost small"
					onClick={() => act("approve")}
				>
					通过
				</button>
			) : null}
			{asset.review_state !== "rejected" ? (
				<button
					type="button"
					className="ghost small"
					onClick={() => act("reject")}
				>
					打回
				</button>
			) : null}
			<button
				type="button"
				className="ghost small"
				onClick={() => setReworkOpen(true)}
			>
				修改
			</button>
			{reworkOpen ? (
				<ReviewReworkDialog
					assets={[asset]}
					pending={review.isPending}
					error={review.error}
					onCancel={() => setReworkOpen(false)}
					onSubmit={(input) =>
						review.mutate({
							assetId: input.assetId,
							action: "rework",
							note: input.note,
							parameters: input.parameters,
						})
					}
					onVersionSelected={onVersionSelected}
				/>
			) : null}
			{review.error instanceof Error ? (
				<span className="form-error">{review.error.message}</span>
			) : null}
		</span>
	);
}
