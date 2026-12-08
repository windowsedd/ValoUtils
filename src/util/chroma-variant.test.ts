import { describe, expect, test } from "bun:test";
import { chromaVariant } from "./valorant-assets";

describe("chromaVariant", () => {
  test("reads the bracketed variant in every locale", () => {
    expect(
      chromaVariant({
        "en-US": "Reaver Vandal Level 4\r\n(Variant 2 Black)",
        "ko-KR": "약탈자 밴달 4레벨\n(변형 2 검은색)",
        "zh-TW": "掠奪印象 暴徒 等級4\n（幻彩2 黑色）",
      }),
    ).toEqual({ "en-US": "Variant 2 Black", "ko-KR": "변형 2 검은색", "zh-TW": "幻彩2 黑色" });
  });

  test("the base chroma has no variant", () => {
    expect(chromaVariant({ "en-US": "Reaver Vandal" })).toBeNull();
    expect(chromaVariant("Standard Vandal")).toBeNull();
    expect(chromaVariant(null)).toBeNull();
  });
});
