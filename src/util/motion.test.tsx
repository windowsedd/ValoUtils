import { describe, expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { PageTabs } from "@/components/section-card";
import { ChatChannelRail } from "@/pages/chat/chat-channel-rail";
import { MOTION, nextTabIndex, resolveTransition, tabDirection, TabPanelContent } from "./motion";

describe("tab motion helpers", () => {
	test("tabDirection tracks forward, backward and unchanged switches", () => {
		expect(tabDirection(0, 2)).toBe(1);
		expect(tabDirection(3, 1)).toBe(-1);
		expect(tabDirection(2, 2)).toBe(0);
		expect(tabDirection(-1, 1)).toBe(0);
	});

	test("nextTabIndex wraps horizontal and vertical tablists and supports Home/End", () => {
		expect(nextTabIndex(0, 4, "ArrowRight")).toBe(1);
		expect(nextTabIndex(3, 4, "ArrowRight")).toBe(0);
		expect(nextTabIndex(0, 4, "ArrowLeft")).toBe(3);
		expect(nextTabIndex(2, 4, "Home")).toBe(0);
		expect(nextTabIndex(0, 4, "End")).toBe(3);
		expect(nextTabIndex(0, 4, "ArrowDown")).toBeNull();
		expect(nextTabIndex(0, 4, "ArrowDown", "vertical")).toBe(1);
		expect(nextTabIndex(0, 4, "ArrowUp", "vertical")).toBe(3);
		expect(nextTabIndex(0, 0, "ArrowRight")).toBeNull();
	});

	test("resolveTransition drops animation for reduced motion or keyboard switches", () => {
		expect(resolveTransition(MOTION.tabIndicator, { reducedMotion: false, instant: false })).toBe(
			MOTION.tabIndicator,
		);
		expect(resolveTransition(MOTION.tabIndicator, { reducedMotion: true, instant: false })).toBe(
			MOTION.instant,
		);
		expect(resolveTransition(MOTION.tabIndicator, { reducedMotion: false, instant: true })).toBe(
			MOTION.instant,
		);
	});

	test("PageTabs renders shared-element indicator on active tab and roving tabindex", () => {
		const markup = renderToStaticMarkup(
			<PageTabs
				label="Settings"
				value="chat"
				onChange={() => {}}
				tabs={[
					{ id: "general", label: "General" },
					{ id: "chat", label: "Chat" },
					{ id: "advanced", label: "Advanced" },
				]}
			/>,
		);
		expect(markup).toContain('data-tab-indicator=""');
		expect(markup).toContain('aria-selected="true"');
		expect(markup).toContain('tabindex="0"');
		expect(markup).toContain('tabindex="-1"');
	});

	test("ChatChannelRail renders shared-element active pill", () => {
		const markup = renderToStaticMarkup(
			<ChatChannelRail
				selected="team"
				available={{ friends: true, party: true, team: true, all: false }}
				labels={{ friends: "Friends", party: "Party", team: "Team", all: "All" }}
				onSelect={() => {}}
			/>,
		);
		expect(markup).toContain('data-channel-pill=""');
		expect(markup).toContain('aria-pressed="true"');
	});

	test("TabPanelContent renders its children cleanly on initial paint", () => {
		const markup = renderToStaticMarkup(
			<TabPanelContent activeKey="general" index={0}>
				<span>General body</span>
			</TabPanelContent>,
		);
		expect(markup).toContain("General body");
	});
});
