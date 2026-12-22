import { useEffect, useState } from "react";

import type { ResourceScope } from "./api/types";

/** 资源库面板的全局/工程作用域；未选择工程时回到全局。 */
export function useResourceScope(projectId: string | null) {
	const [scope, setScope] = useState<ResourceScope>(
		projectId ? "project" : "global",
	);
	useEffect(() => {
		if (!projectId) setScope("global");
	}, [projectId]);
	return [scope, setScope] as const;
}
