import type { Quality, ReviewState } from "../../shared/api/types";

export function ReviewFilterSelect({
	value,
	onChange,
}: {
	value: "all" | ReviewState;
	onChange: (value: "all" | ReviewState) => void;
}) {
	return (
		<select
			aria-label="审阅状态"
			value={value}
			onChange={(event) =>
				onChange(event.target.value as "all" | ReviewState)
			}
		>
			<option value="all">全部审阅</option>
			<option value="pending">待审</option>
			<option value="approved">通过</option>
			<option value="rejected">打回</option>
			<option value="rework">返工</option>
		</select>
	);
}

export function QualityFilterSelect({
	value,
	onChange,
}: {
	value: "all" | Quality;
	onChange: (value: "all" | Quality) => void;
}) {
	return (
		<select
			aria-label="体检状态"
			value={value}
			onChange={(event) => onChange(event.target.value as "all" | Quality)}
		>
			<option value="all">全部体检</option>
			<option value="pass">通过</option>
			<option value="warn">警告</option>
			<option value="fail">不合格</option>
			<option value="unchecked">未体检</option>
		</select>
	);
}
