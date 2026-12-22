export function AiRefineRoundsSelect({
	value,
	disabled,
	onChange,
}: {
	value: number;
	disabled: boolean;
	onChange: (value: number) => void;
}) {
	return (
		<select
			aria-label="AI 细化轮数"
			value={value}
			disabled={disabled}
			onChange={(event) => onChange(Number(event.target.value))}
		>
			<option value={1}>1 轮</option>
			<option value={2}>2 轮</option>
			<option value={3}>3 轮</option>
		</select>
	);
}
