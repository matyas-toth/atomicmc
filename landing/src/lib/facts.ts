import { DOCS, REPO } from "./release";

/** What plays like on Paper 1.21.8, by the categories of `parity/REPORT.md`. */
export const PARITY = [
  "Mob AI",
  "Ender Dragon Fight",
  "World Generation",
  "Combat",
  "Redstone",
  "Pistons",
  "Raids",
  "Nether Portals",
  "Elytra Flight",
  "Trial Chambers",
  "Crafting",
  "Loot Tables",
  "Fluids",
  "Lighting",
  "Weather",
  "Fishing",
  "Advancements",
  "Vanilla Commands",
] as const;

export const LINKS = {
  repo: REPO,
  discord: "https://discord.gg/RJ3BYtbzd5",
  docs: `${DOCS}/README.md`,
  sdk: `${DOCS}/sdk/README.md`,
  plugins: `${DOCS}/plugins.md`,
  bridge: `${DOCS}/thebridge.md`,
  parity: `${REPO}/blob/master/parity/REPORT.md`,
} as const;

/** The seven switches of `[gameplay]`, by the names people know them. */
export const SWITCHES = [
  "World generation",
  "Combat",
  "Weather",
  "Day and night",
  "Mob AI",
  "Advancements",
  "Seeing other players",
] as const;
