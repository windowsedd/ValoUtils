import type { LivePlayer, WeaponSkin } from "@/types/live-game";
import {
  getMaps,
  getPlayerCard,
  getSeasonAssets,
  getTiers,
  getWeaponSkin,
  getWeapons,
  weaponSkinKey,
  type AgentAsset,
  type CardAsset,
  type MapAsset,
  type SeasonAsset,
  type SkinAsset,
  type TierAsset,
  type WeaponAsset,
} from "@/util/valorant-assets";
import { useAgentAssets } from "@/util/use-agent-assets";
import { useEffect, useMemo, useState } from "react";

export type LiveGameAssets = {
  agents: Map<string, AgentAsset>;
  tiers: Map<number, TierAsset>;
  maps: Map<string, MapAsset>;
  seasons: Map<string, SeasonAsset>;
  skins: Map<string, SkinAsset | null>;
  cards: Map<string, CardAsset | null>;
  /** Default (standard skin) art per weapon uuid, shown when a skin has none. */
  weapons: Map<string, WeaponAsset>;
};

async function pooled<T>(tasks: (() => Promise<T>)[], concurrency = 4): Promise<T[]> {
  const results: T[] = Array(tasks.length);
  let next = 0;
  const worker = async () => {
    while (next < tasks.length) {
      const index = next++;
      results[index] = await tasks[index]();
    }
  };
  await Promise.all(Array.from({ length: Math.min(concurrency, tasks.length) }, worker));
  return results;
}

export const useLiveGameAssets = (players: LivePlayer[]): LiveGameAssets => {
  const [assets, setAssets] = useState<Omit<LiveGameAssets, "agents">>({
    tiers: new Map(),
    maps: new Map(),
    seasons: new Map(),
    skins: new Map(),
    cards: new Map(),
    weapons: new Map(),
  });

  useEffect(() => {
    let cancelled = false;
    Promise.all([getTiers(), getMaps(), getSeasonAssets(), getWeapons()]).then(
      ([tiers, maps, seasons, weapons]) => {
        if (!cancelled) setAssets((current) => ({ ...current, tiers, maps, seasons, weapons }));
      },
    );
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    const weapons: WeaponSkin[] = [];
    for (const player of players) {
      if (player.loadout)
        weapons.push(player.loadout.vandal, player.loadout.phantom, player.loadout.knife);
    }
    const uniqueWeapons = [
      ...new Map(weapons.filter(Boolean).map((weapon) => [weaponSkinKey(weapon), weapon])).values(),
    ];
    pooled(
      uniqueWeapons.map(
        (weapon) => () =>
          getWeaponSkin(weapon).then((asset) => [weaponSkinKey(weapon)!, asset] as const),
      ),
    ).then((entries) => {
      if (cancelled) return;
      setAssets((current) => {
        const skins = new Map(current.skins);
        for (const [key, asset] of entries) skins.set(key, asset);
        return { ...current, skins };
      });
    });

    const cardIds = [
      ...new Set(players.map((player) => player.cardId).filter(Boolean) as string[]),
    ];
    pooled(
      cardIds.map(
        (id) => () => getPlayerCard(id).then((asset) => [id.toLowerCase(), asset] as const),
      ),
    ).then((entries) => {
      if (cancelled) return;
      setAssets((current) => {
        const cards = new Map(current.cards);
        for (const [key, asset] of entries) cards.set(key, asset);
        return { ...current, cards };
      });
    });
    return () => {
      cancelled = true;
    };
  }, [players]);

  const agents = useAgentAssets(players.map((player) => player.characterId));
  return useMemo(() => ({ ...assets, agents }), [assets, agents]);
};
