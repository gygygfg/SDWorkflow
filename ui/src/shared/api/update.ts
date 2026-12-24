import { api, type Data, queryString } from "./client";
import type { UpdateApply, UpdateStatus } from "./types";

export const updateApi = {
	status: () => api.get<Data<UpdateStatus>>("/api/v1/update/status"),
	check: () => api.post<Data<UpdateStatus>>("/api/v1/update/check"),
	apply: (target: "desktop" | "mobile" = "desktop") =>
		api.post<Data<UpdateApply>>(
			`/api/v1/update/apply${queryString({ target })}`,
		),
};
