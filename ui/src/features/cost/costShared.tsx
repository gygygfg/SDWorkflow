export const DAYS = [7, 30, 90];

export function money(value: number): string {
	return value.toFixed(value >= 1 ? 2 : 4);
}

export function CostWindowControls({
	days,
	onDaysChange,
	onRefresh,
	fetching,
	children,
}: {
	days: number;
	onDaysChange: (days: number) => void;
	onRefresh: () => void;
	fetching: boolean;
	children?: React.ReactNode;
}) {
	return (
		<div className="config-actions">
			<select
				value={days}
				onChange={(event) => onDaysChange(Number(event.target.value))}
			>
				{DAYS.map((value) => (
					<option key={value} value={value}>
						最近 {value} 天
					</option>
				))}
			</select>
			<button
				type="button"
				className="ghost"
				onClick={onRefresh}
				disabled={fetching}
			>
				{fetching ? "刷新中…" : "刷新"}
			</button>
			{children}
		</div>
	);
}
