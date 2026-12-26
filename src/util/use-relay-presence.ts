import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { listenEvent } from "@/util/ipc";

export type PresenceMode = "online" | "offline" | "mobile";

export type PresenceInfo = {
	mode: PresenceMode;
	relayRunning: boolean;
	relayPort: number | null;
	activeConnections: number;
	upstreamReady: boolean;
	lastWarning: string | null;
};

type PresenceReply = { success?: boolean; presence?: PresenceInfo } | null | undefined;

const REFRESH_MS = 4000;

/** The chat relay and presence mode, from the app's own memory. `apply` takes a command's reply. */
export const useRelayPresence = () => {
	const [presence, setPresence] = useState<PresenceInfo | null>(null);
	/** A failed reply keeps the last known state. */
	const apply = useCallback((reply: PresenceReply) => {
		if (reply?.success && reply.presence) setPresence(reply.presence);
	}, []);
	useEffect(() => {
		let active = true;
		const read = () => {
			invoke<PresenceReply>("presence_status_get")
				.then((reply) => {
					if (active) apply(reply);
				})
				.catch(() => {});
		};
		const stop = listenEvent<PresenceReply>("presence:status-changed", apply);
		read();
		const timer = setInterval(read, REFRESH_MS);
		return () => {
			active = false;
			clearInterval(timer);
			stop();
		};
	}, [apply]);
	return { presence, apply };
};

export type ChatLink = "connected" | "waiting" | "off";

/** Same reading as the tray menu's first line (`status_text` in tray.rs). */
export const chatLink = (presence: Pick<PresenceInfo, "relayRunning" | "activeConnections">): ChatLink =>
	!presence.relayRunning ? "off" : presence.activeConnections > 0 ? "connected" : "waiting";
