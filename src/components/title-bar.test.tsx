import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { chatLink } from "@/util/use-relay-presence";

const root = join(import.meta.dir, "../..");
const read = (path: string) => readFileSync(join(root, path), "utf8");

describe("title bar", () => {
	test("chat status reads the relay like the tray does", () => {
		expect(chatLink({ relayRunning: false, activeConnections: 1 })).toBe("off");
		expect(chatLink({ relayRunning: true, activeConnections: 0 })).toBe("waiting");
		expect(chatLink({ relayRunning: true, activeConnections: 2 })).toBe("connected");
	});

	test("the app draws the only title bar and may use every window button", () => {
		const [window] = JSON.parse(read("src-tauri/tauri.conf.json")).app.windows;
		expect(window.decorations).toBe(false);
		const { permissions } = JSON.parse(read("src-tauri/capabilities/default.json"));
		for (const action of ["start-dragging", "minimize", "toggle-maximize", "close"]) {
			expect(permissions).toContain(`core:window:allow-${action}`);
		}
		expect(read("src/components/router.tsx")).toContain("<TitleBar");
		expect(read("src/components/title-bar.tsx")).toContain('invoke<string>("version")');
	});

	test("the window can be dragged while it starts, before the bar is there", () => {
		expect(read("index.html")).toMatch(/<div id="splash"[^>]*data-tauri-drag-region="deep"/);
	});
});
