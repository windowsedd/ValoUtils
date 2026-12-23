import { expect, test } from "bun:test";
import { nameReplacer } from "./chat-names";

const hide = nameReplacer([
  { name: "Maple#NA1", label: "Sage" },
  { name: "Maple Leaf#7", label: "Jett" },
  { name: "測試員#0000", label: "Yoru" },
  { name: "a.b (c)#x", label: "Omen" },
  { name: "", label: "nobody" },
]);

test("typed names are swapped with or without the tag, in any case or spacing", () => {
  expect(hide("nice MAPLE#na1!")).toBe("nice Sage!");
  expect(hide("maple, wtf")).toBe("Sage, wtf");
  expect(hide("mapleleaf and Maple Leaf#7")).toBe("Jett and Jett");
  expect(hide("a.b (c) lol")).toBe("Omen lol");
});

test("names in Chinese or next to it are found, and longer words are left alone", () => {
  expect(hide("看測試員在幹嘛")).toBe("看Yoru在幹嘛");
  expect(hide("謝謝maple啦")).toBe("謝謝Sage啦");
  expect(hide("maples mapleton")).toBe("maples mapleton");
  expect(hide("gg wp")).toBe("gg wp");
});

test("a one-letter name only counts with its tag, and no names changes nothing", () => {
  const one = nameReplacer([{ name: "I#99", label: "Sova" }]);
  expect(one("I think i#99 left")).toBe("I think Sova left");
  expect(nameReplacer([])("Maple")).toBe("Maple");
});
