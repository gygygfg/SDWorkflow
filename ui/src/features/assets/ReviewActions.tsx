import { useMutation, useQueryClient } from '@tanstack/react-query';

import { assetsApi } from '../../shared/api/projects';
import type { ReviewAction } from '../../shared/api/types';

export function ReviewActions({ assetId }: { assetId: string }) {
  const queryClient = useQueryClient();
  const review = useMutation({
    mutationFn: (input: { action: ReviewAction; note: string }) =>
      assetsApi.review(assetId, input.action, input.note),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['assets'] });
      void queryClient.invalidateQueries({ queryKey: ['branch-assets'] });
      void queryClient.invalidateQueries({ queryKey: ['review-assets'] });
      void queryClient.invalidateQueries({ queryKey: ['review-summary'] });
      void queryClient.invalidateQueries({ queryKey: ['asset-labels', assetId] });
      void queryClient.invalidateQueries({ queryKey: ['asset-reviews', assetId] });
      void queryClient.invalidateQueries({ queryKey: ['export-check'] });
    },
  });

  const act = (action: ReviewAction) => {
    let note = '';
    if (action !== 'approve') {
      const input = window.prompt(
        action === 'reject' ? '打回原因' : '返工要求',
        '',
      );
      if (input === null || !input.trim()) return;
      note = input.trim();
    }
    review.mutate({ action, note });
  };

  return (
    <span className="review-actions">
      <button className="ghost small" onClick={() => act('approve')}>
        通过
      </button>
      <button className="ghost small" onClick={() => act('reject')}>
        打回
      </button>
      <button className="ghost small" onClick={() => act('rework')}>
        返工
      </button>
      {review.error instanceof Error ? (
        <span className="form-error">{review.error.message}</span>
      ) : null}
    </span>
  );
}
