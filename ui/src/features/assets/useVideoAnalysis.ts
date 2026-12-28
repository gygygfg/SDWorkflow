import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { jobsApi } from "../../shared/api/jobs";
import { assetsApi } from "../../shared/api/projects";
import type { VideoShots } from "../../shared/api/types";

export function useVideoAnalysis(projectId: string) {
	const queryClient = useQueryClient();
	const [shots, setShots] = useState<Record<string, VideoShots>>({});

	useEffect(() => {
		setShots({});
	}, [projectId]);

	const describe = useMutation({
		mutationFn: (assetId: string) =>
			jobsApi.create({
				project_id: projectId,
				kind: "vision",
				input: {
					asset_id: assetId,
					prompt: "描述这个镜头的画面、人物和动作",
					shots: true,
				},
			}),
		onSuccess: () => {
			void queryClient.invalidateQueries({ queryKey: ["jobs", projectId] });
		},
	});

	const analyze = useMutation({
		mutationFn: (assetId: string) => assetsApi.shots(assetId),
		onSuccess: (result) => {
			setShots((old) => ({
				...old,
				[result.data.asset_id]: result.data,
			}));
		},
	});

	return { shots, describe, analyze };
}
