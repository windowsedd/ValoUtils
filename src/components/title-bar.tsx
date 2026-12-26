import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import valoUtilsIcon from "../../src-tauri/icons/32x32.png";
import { reportIpcError } from "@/util/ipc";
import { chatLink, useRelayPresence, type ChatLink } from "@/util/use-relay-presence";

const DOT: Record<ChatLink, string> = {
	connected: "bg-(--signal-pos)",
	waiting: "bg-(--signal-warn)",
	off: "bg-(--text-muted)",
};

/** Whether Riot chat runs through ValoUtils, and how you appear when that isn't Online. Opens Bot → Relay. */
const ChatStatus = ({ onOpen }: { onOpen?: () => void }) => {
	const { t } = useTranslation();
	const { presence } = useRelayPresence();
	if (!presence) return null;
	const link = chatLink(presence);
	const mode = link === "connected" && presence.mode !== "online" ? ` · ${t(`riotStatus.presence.${presence.mode}`)}` : "";
	return (
		<button
			type="button"
			tabIndex={-1}
			data-chat-link={link}
			title={t(`titleBar.chatHint.${link}`)}
			disabled={!onOpen}
			onClick={onOpen}
			className="mr-1 flex h-6 min-w-0 shrink-0 items-center gap-1.5 rounded-[6px] px-2 text-[11px] text-(--text-secondary) outline-none transition-colors duration-100 enabled:hover:bg-(--surface-hover) enabled:hover:text-(--text-primary)"
		>
			<span aria-hidden="true" className={`size-1.75 shrink-0 rounded-full ${DOT[link]}`} />
			{t(`titleBar.chat.${link}`)}
			{mode}
		</button>
	);
};

const WindowButton = ({ label, onClick, close = false, children }: { label: string; onClick: () => Promise<void>; close?: boolean; children: ReactNode }) => (
	<button
		type="button"
		// Out of the Tab order, like the buttons Windows draws.
		tabIndex={-1}
		aria-label={label}
		title={label}
		onClick={() => onClick().catch(reportIpcError)}
		className={`grid h-full w-11.5 shrink-0 place-items-center text-(--text-secondary) outline-none transition-colors duration-100 ${
			close ? "hover:bg-[#c42b1c] hover:text-white active:bg-[#b2271a]" : "hover:bg-(--surface-hover) hover:text-(--text-primary) active:bg-(--control)"
		}`}
	>
		<svg aria-hidden="true" viewBox="0 0 10 10" className="size-2.5 fill-none stroke-current" strokeWidth="1">
			{children}
		</svg>
	</button>
);

/**
 * The window's title bar: `decorations` is off in tauri.conf.json, so this draws
 * it. Dragging and double-click to maximize come from `data-tauri-drag-region`;
 * Close asks the window to close, which hides it to the tray (tray.rs). It stays
 * above dialogs, so the window can always be moved and closed.
 */
export const TitleBar = ({ page, onOpenRelay }: { page: string; onOpenRelay?: () => void }) => {
	const { t } = useTranslation();
	const [maximized, setMaximized] = useState(false);
	const [focused, setFocused] = useState(true);
	const [version, setVersion] = useState("");
	useEffect(() => {
		invoke<string>("version")
			.then(setVersion)
			.catch(() => {});
	}, []);
	useEffect(() => {
		const appWindow = getCurrentWindow();
		let active = true;
		const read = () => {
			appWindow
				.isMaximized()
				.then((value) => {
					if (active) setMaximized(value);
				})
				.catch(() => {});
		};
		read();
		const listening = appWindow.onResized(read);
		const focus = () => setFocused(true);
		const blur = () => setFocused(false);
		window.addEventListener("focus", focus);
		window.addEventListener("blur", blur);
		return () => {
			active = false;
			listening.then((stop) => stop()).catch(() => {});
			window.removeEventListener("focus", focus);
			window.removeEventListener("blur", blur);
		};
	}, []);
	return (
		<header
			data-title-bar=""
			data-tauri-drag-region="deep"
			className={`pointer-events-auto relative z-[90] flex h-(--title-bar) shrink-0 items-center bg-(--chrome) text-[12px] select-none ${focused ? "" : "[&>*]:opacity-60"}`}
		>
			<div className="flex min-w-0 flex-1 items-center gap-2 pl-3">
				<img src={valoUtilsIcon} alt="" draggable={false} className="size-4 shrink-0" />
				<span className="shrink-0 font-semibold text-(--text-primary)">ValoUtils</span>
				{version && <span data-app-version="" className="shrink-0 text-[11px] text-(--text-muted)">v{version}</span>}
				<span className="min-w-0 truncate border-l border-(--border) pl-2 text-(--text-secondary)">{page}</span>
			</div>
			<ChatStatus onOpen={onOpenRelay} />
			<div className="flex h-full shrink-0">
				<WindowButton label={t("titleBar.minimize")} onClick={() => getCurrentWindow().minimize()}>
					<path d="M0 5.5h10" />
				</WindowButton>
				<WindowButton label={t(maximized ? "titleBar.restore" : "titleBar.maximize")} onClick={() => getCurrentWindow().toggleMaximize()}>
					{maximized ? <path d="M.5 2.5h7v7h-7zM2.5 2.5v-2h7v7h-2" /> : <path d="M.5.5h9v9h-9z" />}
				</WindowButton>
				<WindowButton close label={t("titleBar.close")} onClick={() => getCurrentWindow().close()}>
					<path d="M0 0l10 10M10 0L0 10" />
				</WindowButton>
			</div>
		</header>
	);
};
