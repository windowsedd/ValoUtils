import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { appliedSize, savedSize, setSize, SIZE } from "@/util/appearance";
import { reportIpcError } from "@/util/ipc";
import { toast } from "@/util/toast";

const STEP = 10;

/** The interface size a key press asks for with Ctrl held, or null for other keys. */
export const sizeForKey = (key: string, current: number): number | null => {
	if (key === "0") return SIZE.default;
	if (key === "+" || key === "=") return current + STEP;
	return key === "-" || key === "_" ? current - STEP : null;
};

/** Ctrl and + / − / 0 change the interface size on any page, as in a browser. */
export const SizeShortcuts = () => {
	const { t } = useTranslation();
	useEffect(() => {
		const onKeyDown = (event: KeyboardEvent) => {
			if (!event.ctrlKey || event.altKey || event.metaKey) return;
			const wanted = sizeForKey(event.key, savedSize());
			if (wanted === null) return;
			event.preventDefault();
			setSize(wanted)
				.then(() => {
					const [chosen, shown] = [savedSize(), appliedSize()];
					toast.info(`${t("settings.size")} ${chosen}%`, {
						// One toast that updates, not one per key press.
						id: "interface-size",
						duration: 1500,
						description: shown < chosen ? t("settings.sizeLimited", { size: shown }) : undefined,
					});
				})
				.catch(reportIpcError);
		};
		window.addEventListener("keydown", onKeyDown);
		return () => window.removeEventListener("keydown", onKeyDown);
	}, [t]);
	return null;
};
