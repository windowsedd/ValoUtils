import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";
import { InlineLoading, LoadingLogo, PageLoading } from "./loading";

const css = readFileSync(join(import.meta.dir, "../index.css"), "utf8");
const splash = readFileSync(join(import.meta.dir, "../../index.html"), "utf8");

describe("loading", () => {
	test("both sizes announce their label once and hide the picture from screen readers", () => {
		for (const markup of [
			renderToStaticMarkup(<PageLoading label="Loading store..." />),
			renderToStaticMarkup(<InlineLoading label="Loading store..." />),
		]) {
			expect(markup).toContain('role="status"');
			expect(markup.match(/Loading store/g)).toHaveLength(1);
			expect(markup).toMatch(/<svg[^>]*aria-hidden="true"[^>]*loading-(mark|logo)/);
		}
	});

	test("a page shows the logo with a turning wrench, and the startup screen draws the same one", () => {
		const page = renderToStaticMarkup(<PageLoading label="x" />);
		expect(page).toContain("loading-logo");
		expect(page).toContain("loading-bar");
		expect(renderToStaticMarkup(<InlineLoading label="x" />)).not.toContain("loading-bar");
		const markup = renderToStaticMarkup(<LoadingLogo />);
		expect(markup).toContain("data-wrench");
		expect(css).toContain(".loading-logo [data-wrench]");
		const shapes = [...markup.matchAll(/ d="([^"]+)"/g)].map((match) => match[1]!);
		expect(shapes).toHaveLength(2);
		for (const shape of shapes) expect(splash).toContain(shape);
	});

	test("every line of the crosshair moves, and only by transform", () => {
		const markup = renderToStaticMarkup(<InlineLoading label="x" />);
		for (const line of ["up", "right", "down", "left"]) {
			expect(markup).toContain(`data-line="${line}"`);
			expect(css).toContain(`.loading-mark [data-line="${line}"]`);
		}
		const frames = css.slice(css.indexOf("@keyframes loading-spread"));
		expect(frames.slice(0, frames.indexOf("\n}"))).not.toMatch(/opacity|width|height/);
	});
});
