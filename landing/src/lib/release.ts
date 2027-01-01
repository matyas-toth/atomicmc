export const REPO = "https://github.com/matyas-toth/atomicmc";
export const DOCS = `${REPO}/blob/master/docs`;

export const TARGETS = [
  { id: "windows-x64", os: "Windows", name: "Windows" },
  { id: "windows-arm64", os: "Windows", name: "Windows ARM" },
  { id: "linux-x64", os: "Linux", name: "Linux" },
  { id: "linux-arm64", os: "Linux", name: "Linux ARM" },
] as const;

export type Target = (typeof TARGETS)[number]["id"];
export type Downloads = Record<Target, string>;
export type Release = { downloads: Downloads; version?: string; date?: string };

type Answer = { draft: boolean; tag_name: string; published_at: string; assets: { name: string; browser_download_url: string }[] };

/**
 * The newest build, with a link for every system. Builds are pre-releases, so GitHub's `/releases/latest` does not find
 * them. Without an answer from GitHub, the buttons lead to the list of releases.
 */
export async function getRelease(): Promise<Release> {
  try {
    const answer = await fetch("https://api.github.com/repos/matyas-toth/atomicmc/releases?per_page=10", {
      headers: { Accept: "application/vnd.github+json" },
      next: { revalidate: 600 },
    });
    if (answer.ok)
      for (const release of (await answer.json()) as Answer[]) {
        if (release.draft) continue;
        const found = TARGETS.map((t) => {
          const asset = release.assets.find((a) => a.name.replace(/\.exe$/, "").endsWith(`-${t.id}`));
          return asset && ([t.id, asset.browser_download_url] as const);
        });
        if (found.every((f) => f !== undefined))
          return { downloads: Object.fromEntries(found) as Downloads, version: release.tag_name, date: release.published_at };
      }
  } catch {
    // Builds without a connection still get a page.
  }
  return { downloads: Object.fromEntries(TARGETS.map((t) => [t.id, `${REPO}/releases`])) as Downloads };
}
