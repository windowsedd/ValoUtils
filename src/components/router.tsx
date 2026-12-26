import { openBotTab } from "@/util/deep-links";
import { reportIpcError } from "@/util/ipc";
import { invoke } from "@tauri-apps/api/core";
import React, { createContext, useContext, useEffect, useMemo, useRef, useState } from "react";
import { Route } from "@/types/router";
import { TitleBar } from "@/components/title-bar";
import RiotStatusBar from "@/components/riot-status-bar";
import { NavbarRail } from "@/components/navbar-rail";
import { RouteErrorBoundary } from "@/components/route-error-boundary";
import { PlayerPageOverlay } from "@/components/player-page-overlay";
import { TabPanelContent } from "@/util/motion";
import { useTranslation } from "react-i18next";
import { partitionNavbarRoutes } from "@/util/navbar-routes";
import {
	filterVisibleRoutes,
	normalizeHiddenTabs,
	resolveSelectedRouteId,
} from "@/util/navigation-tabs";

type RouterProps = {
	routes: Route[];
};

type RouterContextValue = {
	routes: Route[];
	/** Whether the user has asked for the Logs tab on the rail. */
	showLogsTab: boolean;
	allRoutes: Route[];
};

const RouterContext = createContext<RouterContextValue>({
	routes: [],
	showLogsTab: false,
	allRoutes: [],
});

export const useConfiguredRoutes = () => useContext(RouterContext).allRoutes;

// Custom hook to use the router context
const useRouter = () => {
	const routerContext = useContext(RouterContext);

	if (!routerContext) {
		throw new Error("useRouter must be used within a RouterProvider");
	}

	const [selectedId, setSelectedId] = useState<string>(routerContext.routes[0]?.id ?? "");
	const resolvedSelectedId = resolveSelectedRouteId(routerContext.routes, selectedId);
	const body = routerContext.routes.find((route) => route.id === resolvedSelectedId)?.component;

	useEffect(() => {
		if (resolvedSelectedId !== selectedId) setSelectedId(resolvedSelectedId);
	}, [resolvedSelectedId, selectedId]);

	const goTo = (id: string) => {
		const routeIndex = routerContext.routes.findIndex((route) => route.id === id);
		if (routeIndex !== -1) {
			console.log(`Going to route with id "${id}"`);
			setSelectedId(id);
		} else {
			console.error(`Route with id "${id}" not found.`);
		}
	};

	const goToIndex = (index: number) => {
		const route = routerContext.routes[index];
		if (route) {
			setSelectedId(route.id);
		} else {
			console.error(`Route with index "${index}" not found.`);
		}
	};

	return { selectedId: resolvedSelectedId, body, goTo, goToIndex };
};
const RouterProvider: React.FC<
	RouterProps & {
		children: React.ReactNode | React.ReactNode[];
	}
> = ({ routes: allRoutes, children }) => {
	const [hiddenTabs, setHiddenTabs] = useState<string[]>([]);
	const [showLogsTab, setShowLogsTab] = useState(false);

	useEffect(() => {
const onConfigLoaded = (message: any) => {

			try {
				const config = message;
				setHiddenTabs(normalizeHiddenTabs(config?.hiddenTabs));
				setShowLogsTab(config?.showLogsTab === true);
			} catch {
				setHiddenTabs([]);
				setShowLogsTab(false);
			}
		};

		let active = true;

		invoke<any>("config_get_all").then(reply => { if (active) onConfigLoaded(reply); }).catch(error => { if (active) onConfigLoaded({ success: false, error: String(error) }); });

		return () => { active = false; };
}, []);

	useEffect(() => {
const onConfigChanged = (event: Event) => {
			const detail = (event as CustomEvent<{ key?: string; value?: unknown }>).detail;
			if (detail?.key === "hiddenTabs") setHiddenTabs(normalizeHiddenTabs(detail.value));
			if (detail?.key === "showLogsTab") setShowLogsTab(detail.value === true);
		};

		window.addEventListener("valoutils:config-changed", onConfigChanged);
		return () => window.removeEventListener("valoutils:config-changed", onConfigChanged);
	}, []);

	const routes = useMemo(
		() => filterVisibleRoutes(allRoutes, hiddenTabs),
		[allRoutes, hiddenTabs],
	);
	return (
		<RouterContext.Provider value={{ routes, showLogsTab, allRoutes }}>
			{children}
		</RouterContext.Provider>
	);
};

/** The title bar, `banner` (above every page), the rail and the page. */
const Router = ({ banner }: { banner?: React.ReactNode }) => {
	const { routes, showLogsTab, allRoutes } = useContext(RouterContext);
	const { selectedId, body, goTo } = useRouter();
	const { t } = useTranslation();
	const { directRoutes, logsRoute, settingsRoute } = partitionNavbarRoutes(
		routes,
		"settings",
		showLogsTab,
	);
	const [instantNav, setInstantNav] = useState(false);
	const orderedRouteIds = useMemo(
		() => [
			...directRoutes.map((route) => route.id),
			...(logsRoute ? [logsRoute.id] : []),
			...(settingsRoute ? [settingsRoute.id] : []),
		],
		[directRoutes, logsRoute, settingsRoute],
	);
	const activeRouteIndex = orderedRouteIds.indexOf(selectedId);

	// Other parts of the app (e.g. valoutils:// links) ask for a page this way.
	const goToRef = useRef(goTo);
	goToRef.current = goTo;
	useEffect(() => {
		const onNavigate = (event: Event) => {
			const routeId = (event as CustomEvent<{ routeId?: string }>).detail?.routeId;
			if (routeId) {
				setInstantNav(false);
				goToRef.current(routeId);
			}
		};
		window.addEventListener("valoutils:navigate", onNavigate);
		return () => window.removeEventListener("valoutils:navigate", onNavigate);
	}, []);

	const selectRoute = (routeId: string, modality: "pointer" | "keyboard" = "pointer") => {
		setInstantNav(modality === "keyboard");
		goTo(routeId);
		invoke("analytics_track", { args: ["tab_change", JSON.stringify({ tab: routeId })] }).catch(reportIpcError);
	};

	// Every page, Chat included, sits on a rounded sheet inset from the window,
	// so its edges line up with the floating dock beside it.
	const page = (
		<RouteErrorBoundary key={selectedId} label={selectedId}>
			{body}
		</RouteErrorBoundary>
	);

	return (
		<div className="flex h-full min-h-0 w-full flex-col">
		<TitleBar
			page={t(allRoutes.find((route) => route.id === selectedId)?.title ?? "")}
			// Not offered while the Bot page is hidden in Settings.
			onOpenRelay={routes.some((route) => route.id === "fake-player") ? () => {
				openBotTab("relay");
				selectRoute("fake-player");
			} : undefined}
		/>
		{banner}
		<div
			className="flex min-h-0 w-full flex-1 overflow-hidden bg-(--chrome)"
			data-router-layout="command-rail"
		>
			<NavbarRail
				directRoutes={directRoutes}
				logsRoute={logsRoute}
				settingsRoute={settingsRoute}
				selectedId={selectedId}
				translate={t}
				onSelect={selectRoute}
				statusControl={<RiotStatusBar compact />}
			/>
			<main className="min-w-0 flex-1 py-2.5 pr-2.5 pl-2" data-page-frame="sheet">
				<div className="page-sheet relative h-full overflow-hidden rounded-[16px] border border-(--border) bg-(--background)">
					<TabPanelContent
						axis="y"
						activeKey={selectedId}
						index={activeRouteIndex}
						instant={instantNav}
						className="page-sheet-motion h-full overflow-y-auto"
					>
						{page}
					</TabPanelContent>
					{/* View profile pages sit over the page, which stays mounted for Back. */}
					<PlayerPageOverlay key={selectedId} />
				</div>
			</main>
		</div>
		</div>
	);
};

export { Router, RouterProvider, useRouter };
