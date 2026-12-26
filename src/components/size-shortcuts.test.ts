import { expect, test } from "bun:test";
import { sizeForKey } from "./size-shortcuts";

test("Ctrl with + − 0 asks for a larger, smaller or normal interface", () => {
	expect(sizeForKey("=", 100)).toBe(110);
	expect(sizeForKey("+", 100)).toBe(110);
	expect(sizeForKey("-", 100)).toBe(90);
	expect(sizeForKey("0", 170)).toBe(100);
	expect(sizeForKey("c", 100)).toBeNull();
});
