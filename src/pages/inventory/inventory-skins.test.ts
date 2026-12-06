import { describe, expect, test } from "bun:test";
import type { InventoryItem } from "./inventory-state";
import {
  estimateTopUp,
  listPrice,
  resolveOwnedSkins,
  summarizeSkins,
  type SkinRecord,
  type SkinTheme,
} from "./inventory-skins";

const rec = (
  partial: Partial<SkinRecord> & Pick<SkinRecord, "skinId" | "weaponId">,
): SkinRecord => ({
  levelIds: [`${partial.skinId}-lv1`],
  name: partial.skinId,
  icon: "",
  weaponName: partial.weaponId,
  melee: false,
  themeId: null,
  themeName: null,
  tierName: "Premium",
  standard: false,
  ...partial,
});

const item = (id: string, kind: InventoryItem["kind"] = "skins"): InventoryItem => ({
  itemId: id,
  itemTypeId: kind,
  kind,
  price: null,
});

describe("skin list prices and top-up", () => {
  test("melee is twice the gun list price of the same rarity", () => {
    expect(listPrice("Exclusive", false)).toBe(2175);
    expect(listPrice("Exclusive", true)).toBe(4350);
    expect(listPrice("Ultra", false)).toBe(2475);
    expect(listPrice("Premium", false)).toBe(1775);
    expect(listPrice("Exclusive", true, 4000)).toBe(4000);
  });

  test("228,475 VP converts to the report's USD and TWD", () => {
    expect(estimateTopUp(228_475)).toEqual({ usd: 354.9, twd: 63_090 });
    expect(estimateTopUp(0)).toEqual({ usd: 0, twd: 0 });
  });
});

describe("purchased skin summary", () => {
  const skinsByItemId = new Map<string, SkinRecord>();
  const put = (record: SkinRecord) => {
    skinsByItemId.set(record.skinId, record);
    for (const level of record.levelIds) skinsByItemId.set(level, record);
  };
  const wing = rec({
    skinId: "wing-vandal",
    weaponId: "vandal",
    weaponName: "Vandal",
    name: "星靈夢翼 暴徒",
    themeId: "wing",
    themeName: "星靈夢翼",
    tierName: "Ultra",
  });
  const wingMelee = rec({
    skinId: "wing-knife",
    weaponId: "melee",
    weaponName: "Melee",
    name: "夢想星翼 魔杖",
    melee: true,
    themeId: "wing",
    themeName: "星靈夢翼",
    tierName: "Exclusive",
  });
  const champVandal = rec({
    skinId: "c23-vandal",
    weaponId: "vandal",
    weaponName: "Vandal",
    name: "Champions 2023 暴徒",
    themeId: "c23",
    themeName: "Champions 2023",
    tierName: "Exclusive",
  });
  const champKnife = rec({
    skinId: "c23-knife",
    weaponId: "melee",
    weaponName: "Melee",
    name: "Champions 2023 苦無",
    melee: true,
    themeId: "c23",
    themeName: "Champions 2023",
    tierName: "Exclusive",
  });
  const passSkin = rec({
    skinId: "bp-vandal",
    weaponId: "vandal",
    weaponName: "Vandal",
    name: "Pass Vandal",
    tierName: "Premium",
  });
  const selectSkin = rec({
    skinId: "select-classic",
    weaponId: "classic",
    weaponName: "Classic",
    name: "Select Classic",
    tierName: "Select",
  });
  const standard = rec({
    skinId: "std-vandal",
    weaponId: "vandal",
    weaponName: "Vandal",
    name: "Standard Vandal",
    tierName: null,
    standard: true,
  });
  for (const record of [wing, wingMelee, champVandal, champKnife, passSkin, selectSkin, standard]) {
    put(record);
  }

  const items: InventoryItem[] = [
    item("wing-vandal-lv1"),
    item("wing-knife-lv1"),
    item("c23-vandal-lv1"),
    item("c23-knife-lv1"),
    item("bp-vandal-lv1"),
    item("select-classic-lv1"),
    item("std-vandal-lv1"),
    item("spray-1", "sprays"),
  ];
  const passRewardIds = new Set(["bp-vandal-lv1"]);
  const themes = new Map<string, SkinTheme>(
    [
      { id: "wing", name: "星靈夢翼", skinIds: ["wing-vandal", "wing-knife"] },
      { id: "c23", name: "Champions 2023", skinIds: ["c23-vandal", "c23-knife"] },
    ].map((theme) => [theme.id, theme]),
  );

  test("counts purchased guns and knives, dropping pass, Select and standard", () => {
    const owned = resolveOwnedSkins(items, skinsByItemId, passRewardIds);
    const summary = summarizeSkins(owned, items, passRewardIds, themes);
    expect(summary.guns).toBe(2);
    expect(summary.knives).toBe(2);
    expect(summary.totalVp).toBe(2475 + 4350 + 2175 + 4350);
    expect(summary.passCount).toBe(1);
    expect(summary.inventoryCount).toBe(8);
    expect(summary.purchasedCount).toBe(7);
    expect(summary.excludedRarity).toBe("Select");
  });

  test("complete shop sets skip pass skins and list melee first", () => {
    const owned = resolveOwnedSkins(items, skinsByItemId, passRewardIds);
    const summary = summarizeSkins(owned, items, passRewardIds, themes);
    expect(summary.completeSets.map((set) => set.name)).toEqual(["星靈夢翼", "Champions 2023"]);
    expect(summary.completeSets[0]).toMatchObject({ owned: 2, total: 2, vp: 2475 + 4350 });
    expect(summary.completeSets[1]).toMatchObject({ owned: 2, total: 2, vp: 2175 + 4350 });
    expect(summary.weaponGroups[0]?.melee).toBe(true);
    expect(summary.weaponGroups[0]?.skins).toHaveLength(2);
    expect(summary.rarities.find((row) => row.tier === "Exclusive")?.count).toBe(3);
    expect(summary.rarities.find((row) => row.tier === "Ultra")?.count).toBe(1);
  });

  test("calculates RP from upgrade levels and extra chromas (including pass skin variants) and VP with battle passes", () => {
    const map = new Map<string, SkinRecord>();
    const add = (record: SkinRecord) => {
      map.set(record.skinId, record);
      for (const lv of record.levelIds) map.set(lv, record);
    };
    add(
      rec({
        skinId: "reaver-vandal",
        weaponId: "vandal",
        weaponName: "Vandal",
        tierName: "Premium",
        levelIds: ["rv-1", "rv-2", "rv-3", "rv-4"],
        chromaIds: ["rv-c0", "rv-c1", "rv-c2", "rv-c3"],
      }),
    );
    add(
      rec({
        skinId: "pass-knife",
        weaponId: "melee",
        weaponName: "Melee",
        melee: true,
        tierName: "Deluxe",
        levelIds: ["pk-1"],
        chromaIds: ["pk-c0", "pk-c1", "pk-c2"],
      }),
    );

    const ownedItems: InventoryItem[] = [
      item("rv-1"),
      item("rv-2"),
      item("rv-3"),
      item("rv-4"),
      item("pk-1"),
    ];
    // Include base chromas (c0) to verify they cost 0 RP, plus 2 shop variants + 1 pass variant.
    const ownedChromas = ["RV-C0", "rv-c1", "RV-C2", "pk-c0", "pk-c1"];
    const passIds = new Set(["pk-1"]);
    const owned = resolveOwnedSkins(ownedItems, map, passIds, ownedChromas);

    const reaver = owned.find((skin) => skin.skinId === "reaver-vandal")!;
    expect(reaver.upgradeLevels).toBe(3);
    expect(reaver.variants).toBe(2);
    expect(reaver.rp).toBe(3 * 10 + 2 * 15);

    const passKnife = owned.find((skin) => skin.skinId === "pass-knife")!;
    expect(passKnife.fromPass).toBe(true);
    expect(passKnife.upgradeLevels).toBe(0);
    expect(passKnife.variants).toBe(1);
    expect(passKnife.rp).toBe(15);

    const seasonContracts = new Set(["bp-act-1", "bp-act-2"]);
    // Include duplicate, uppercase, and a non-Season contract (ignored).
    const summary = summarizeSkins(
      owned,
      ownedItems,
      passIds,
      new Map(),
      ["BP-ACT-1", "bp-act-1", "bp-act-2", "event-pass-free"],
      seasonContracts,
    );
    expect(summary.totalVp).toBe(1775);
    expect(summary.battlePassCount).toBe(2);
    expect(summary.battlePassVp).toBe(2000);
    expect(summary.totalVpUsed).toBe(3775);
    expect(summary.upgradeLevels).toBe(3);
    expect(summary.variants).toBe(3);
    expect(summary.levelRp).toBe(30);
    expect(summary.chromaRp).toBe(45);
    expect(summary.totalRpUsed).toBe(75);
  });
});
