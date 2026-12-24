/** 前后端唯一通信入口。feature 不允许直接 fetch。 */

export type Meta = { request_id?: string };
export type Data<T> = { data: T; meta?: Meta };
export type List<T> = {
	data: T[];
	meta?: Meta & { next_cursor?: string; total?: number };
};

export type ApiErrorPayload = {
	code: string;
	message: string;
	details?: unknown;
	request_id?: string;
};

export class ApiError extends Error {
	readonly code: string;
	readonly status: number;
	readonly details?: unknown;
	readonly requestId?: string;

	constructor(status: number, payload: ApiErrorPayload) {
		super(payload.message);
		this.name = "ApiError";
		this.status = status;
		this.code = payload.code;
		this.details = payload.details;
		this.requestId = payload.request_id;
	}
}

let token: string | null = null;

/** 原生端/测试可以在启动时注入 token；浏览器默认走同源 Cookie。 */
export function setToken(next: string | null) {
	token = next;
}

async function parseResponse<T>(res: Response): Promise<T> {
	const text = await res.text();
	let payload: unknown = null;
	if (text) {
		try {
			payload = JSON.parse(text);
		} catch {
			payload = null;
		}
	}

	if (!res.ok) {
		const body = (payload as { error?: ApiErrorPayload } | null)?.error;
		throw new ApiError(
			res.status,
			body ?? { code: "internal", message: `HTTP ${res.status}` },
		);
	}

	if (res.status === 204) return undefined as T;
	return payload as T;
}

async function request<T>(
	method: string,
	path: string,
	body?: unknown,
): Promise<T> {
	const headers = new Headers();
	if (body !== undefined) headers.set("content-type", "application/json");
	if (token) headers.set("authorization", `Bearer ${token}`);

	const res = await fetch(path, {
		method,
		headers,
		body: body === undefined ? undefined : JSON.stringify(body),
		credentials: "same-origin",
	});
	return parseResponse<T>(res);
}

async function postBytes<T>(
	path: string,
	file: Blob,
	filename: string,
	params: Record<string, string | number | undefined | null> = {},
): Promise<T> {
	const headers = new Headers();
	headers.set("content-type", "application/octet-stream");
	if (token) headers.set("authorization", `Bearer ${token}`);

	const res = await fetch(`${path}${queryString({ ...params, filename })}`, {
		method: "POST",
		headers,
		body: file,
		credentials: "same-origin",
	});
	return parseResponse<T>(res);
}

/** 读取纯文本资源（字幕/文本素材），截断到 limit 字符避免大文件撑爆界面。 */
async function getText(path: string, limit = 4000): Promise<string> {
	const headers = new Headers();
	if (token) headers.set("authorization", `Bearer ${token}`);

	const res = await fetch(path, { headers, credentials: "same-origin" });
	if (!res.ok) {
		throw new ApiError(res.status, {
			code: "internal",
			message: `HTTP ${res.status}`,
		});
	}
	return (await res.text()).slice(0, limit);
}

async function postFile<T>(path: string, file: Blob): Promise<T> {
	const headers = new Headers();
	headers.set("content-type", "application/octet-stream");
	if (token) headers.set("authorization", `Bearer ${token}`);

	const res = await fetch(path, {
		method: "POST",
		headers,
		body: file,
		credentials: "same-origin",
	});
	return parseResponse<T>(res);
}

export const api = {
	get: <T>(path: string) => request<T>("GET", path),
	post: <T>(path: string, body?: unknown) =>
		request<T>("POST", path, body ?? {}),
	put: <T>(path: string, body: unknown) => request<T>("PUT", path, body),
	patch: <T>(path: string, body: unknown) => request<T>("PATCH", path, body),
	delete: <T = void>(path: string) => request<T>("DELETE", path),
	postBytes: <T>(
		path: string,
		file: Blob,
		filename: string,
		params?: Record<string, string | number | undefined | null>,
	) => postBytes<T>(path, file, filename, params),
	postFile: <T>(path: string, file: Blob) => postFile<T>(path, file),
	getText: (path: string, limit?: number) => getText(path, limit),
};

export function queryString(
	params: Record<string, string | number | undefined | null>,
): string {
	const search = new URLSearchParams();
	for (const [key, value] of Object.entries(params)) {
		if (value !== undefined && value !== null && value !== "")
			search.set(key, String(value));
	}
	const value = search.toString();
	return value ? `?${value}` : "";
}
