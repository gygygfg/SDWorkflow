import { useEffect } from "react";

/** 弹窗打开时监听 Esc，关闭后自动解绑。 */
export function useModalEscape(open: boolean, onClose: () => void) {
	useEffect(() => {
		if (!open) return;
		const handleKeyDown = (event: KeyboardEvent) => {
			if (event.key === "Escape") onClose();
		};
		window.addEventListener("keydown", handleKeyDown);
		return () => window.removeEventListener("keydown", handleKeyDown);
	}, [onClose, open]);
}
