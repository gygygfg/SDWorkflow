/** 断言值存在：替代 `!`，在运行时缺失时尽早抛错而不是继续用 undefined 传播。 */
export function must<T>(
	value: T | null | undefined,
	message = "required value is missing",
): T {
	if (value === null || value === undefined) throw new Error(message);
	return value;
}
