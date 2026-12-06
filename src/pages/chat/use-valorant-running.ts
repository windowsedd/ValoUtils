import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

const POLL_MS = 10_000;

/**
 * Whether the VALORANT game process is running (`client_config_status`, the
 * same local check the login panel and relay banner use; no Riot requests).
 * Party, Team and All chat only exist while the game is open, so Chat uses this
 * to say "open VALORANT" instead of "no room detected". `null` until known, and
 * while `enabled` is false nothing is polled.
 */
export const useValorantRunning = (enabled: boolean): boolean | null => {
	const [running, setRunning] = useState<boolean | null>(null);
	useEffect(() => {
		if (!enabled) return;
		let active = true;
		let timer: number | undefined;
		const poll = () => {
			invoke<{ success?: boolean; valorantRunning?: boolean }>("client_config_status")
				.then((reply) => {
					if (active && reply?.success) setRunning(reply.valorantRunning === true);
				})
				.catch(() => {})
				.finally(() => {
					if (active) timer = window.setTimeout(poll, POLL_MS);
				});
		};
		poll();
		return () => {
			active = false;
			window.clearTimeout(timer);
		};
	}, [enabled]);
	return enabled ? running : null;
};
