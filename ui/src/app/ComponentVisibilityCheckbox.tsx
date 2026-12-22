import { updateComponentPrefs } from "./componentPrefs";

export function ComponentVisibilityCheckbox({
	id,
	allowHide,
	hidden,
	ariaLabel,
	testId,
}: {
	id: string;
	allowHide?: boolean;
	hidden?: boolean;
	ariaLabel: string;
	testId: string;
}) {
	return (
		<input
			type="checkbox"
			aria-label={ariaLabel}
			data-testid={testId}
			disabled={allowHide === false}
			checked={allowHide === false ? true : !hidden}
			onChange={(event) =>
				updateComponentPrefs(id, {
					hidden: !event.target.checked,
				})
			}
		/>
	);
}
