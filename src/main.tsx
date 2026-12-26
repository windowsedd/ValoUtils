import { SizeShortcuts } from "@/components/size-shortcuts";
import AlertContainer from "@/components/alert-container.tsx";
import RiotClientWatcher from "@/components/riot-client-watcher.tsx";
import { Router, RouterProvider } from "@/components/router";
import SettingsProfiles from "@/pages/SettingsProfiles.tsx";
import PlayerCareer from "@/pages/PlayerCareer.tsx";
import Friends from "@/pages/Friends.tsx";
import Chat from "@/pages/Chat.tsx";
import Matches from "@/pages/Matches.tsx";
import Store from "@/pages/Store.tsx";
import Settings from "@/pages/Settings.tsx";
import { fetcher } from "@/util/swr";
import { AppToaster } from "@/util/toast";
import React from "react";
import ReactDOM from "react-dom/client";
import {
	LuBot,
	LuFlower2,
	LuCrosshair,
	LuHistory,
	LuInfo,
	LuMessageSquare,
	LuScrollText,
	LuSettings,
	LuSlidersHorizontal,
	LuStore,
	LuTicket,
	LuTrophy,
	LuUsers,
	LuWrench,
} from "react-icons/lu";
import DummyBotPage from "@/pages/DummyBot.tsx";
import Tools from "@/pages/Tools.tsx";
import BattlePass from "@/pages/BattlePass.tsx";
import Bloomline from "@/pages/Bloomline.tsx";
import LiveGame from "@/pages/LiveGame.tsx";
import { LiveGameProvider } from "@/components/live-game/live-game-session";
import { SWRConfig } from "swr";
import { DynamicModalProvider } from "./components/dynamic-modal";
import { DeepLinkWatcher } from "./components/deep-link-watcher";
import { RelayBanner } from "./components/relay-banner";
import "./index.css";
import "./i18n/config";
import { startAppearance } from "./util/appearance";

import About from "./pages/About.tsx";
import Logs from "@/pages/Logs.tsx";

// WebView2 shows the browser's own context menu (Back / Refresh / Save as /
// Inspect …) on right-click, which is meaningless in a desktop app. Suppress
// it everywhere except in text fields, where the native copy/paste menu is
// still useful.
window.addEventListener("contextmenu", (event) => {
	const target = event.target as HTMLElement | null;
	if (target?.closest("input, textarea, [contenteditable='true']")) return;
	event.preventDefault();
});

const AppShell = () => {
	return (
		<React.StrictMode>
			<SWRConfig
				value={{
					fetcher,
					refreshInterval: 10000,
				}}
			>
				<DynamicModalProvider>
				{/* Corner placement — a bottom-centred toast would land
				    squarely on top of the full-width
				    "Check for Updates" button at the bottom of the About page. */}
				<AppToaster />
				<SizeShortcuts />
				<AlertContainer>
					<RouterProvider
						routes={[
							{
								title: "nav.profiles",
								id: "profiles",
								icon: <LuSlidersHorizontal />,
								component: <SettingsProfiles />,
							},
							{
								title: "nav.career",
								id: "career",
								icon: <LuTrophy />,
								component: <PlayerCareer />,
							},
							{
								title: "nav.matches",
								id: "matches",
								icon: <LuHistory />,
								component: <Matches />,
							},
							{
								title: "nav.liveGame",
								id: "live-game",
								icon: <LuCrosshair />,
								component: <LiveGame />,
							},
							{
								title: "nav.friends",
								id: "friends",
								icon: <LuUsers />,
								component: <Friends />,
							},
							{
								title: "nav.chat",
								id: "chat",
								icon: <LuMessageSquare />,
								component: <Chat />,
							},
							{
								title: "nav.tools",
								id: "tools",
								icon: <LuWrench />,
								component: <Tools />,
							},
							{
								title: "nav.store",
								id: "store",
								icon: <LuStore />,
								component: <Store />,
							},
							{
								title: "nav.battlePass",
								id: "battle-pass",
								icon: <LuTicket />,
								component: <BattlePass />,
							},
							{
								title: "nav.bloomline",
								id: "bloomline",
								icon: <LuFlower2 />,
								component: <Bloomline />,
							},
							{
								title: "nav.settings",
								id: "settings",
								icon: <LuSettings />,
								component: <Settings />,
							},
							{
								title: "nav.logs",
								id: "logs",
								icon: <LuScrollText />,
								component: <Logs />,
							},
							{
								title: "nav.about",
								id: "about",
								icon: <LuInfo />,
								component: <About />,
							},
							{
								title: "nav.dummyBot",
								id: "fake-player",
								icon: <LuBot />,
								component: <DummyBotPage />,
							},
						]}
					>
						<DeepLinkWatcher>
						<LiveGameProvider>
							<RiotClientWatcher>
								<div className="flex flex-col h-screen bg-(--background) overflow-hidden">
									<Router banner={<RelayBanner />} />
								</div>
							</RiotClientWatcher>
						</LiveGameProvider>
						</DeepLinkWatcher>
					</RouterProvider>
				</AlertContainer>
				</DynamicModalProvider>
			</SWRConfig>
		</React.StrictMode>
	);
};

startAppearance();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(<AppShell />);

/** Shortest time the launch splash (index.html) stays up, so it never just flickers. */
const SPLASH_MIN_MS = 900;

const hideSplash = () => {
	const splash = document.getElementById("splash");
	if (!splash) return;
	const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
	const wait = reduceMotion ? 0 : Math.max(0, SPLASH_MIN_MS - performance.now());
	window.setTimeout(() => {
		splash.classList.add("splash-hide");
		// Removed after the fade; the timer covers a skipped transitionend.
		window.setTimeout(() => splash.remove(), reduceMotion ? 0 : 400);
	}, wait);
};

// Two frames: the first lets React commit, the second lets it paint underneath.
requestAnimationFrame(() => requestAnimationFrame(hideSplash));

postMessage({ payload: "removeLoading" }, "*");
