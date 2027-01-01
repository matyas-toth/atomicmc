import { LINKS, PARITY, SWITCHES } from "@/lib/facts";
import { FAQ } from "@/lib/faq";
import { DOCS, getRelease, REPO, TARGETS } from "@/lib/release";
import { DESCRIPTION, HEADLINE, NAME, SITE } from "@/lib/site";

export const revalidate = 600;

const raw = (path: string) => `https://raw.githubusercontent.com/matyas-toth/atomicmc/master/docs/${path}`;

/** The page for assistants, as https://llmstxt.org describes it: short, in Markdown, with links to go on. */
export async function GET() {
  const { downloads, version, date } = await getRelease();
  const text = `# ${NAME}

> ${DESCRIPTION}

${HEADLINE}. Website: ${SITE}/

## Facts

- Kind of software: server for Minecraft Java Edition 1.21.8
- Written in: Rust, from scratch. It is not a fork of Paper, Spigot or the vanilla server
- Systems: Windows and Linux, on x64 and ARM64. Java is not needed
- Price and license: free, MIT or Apache 2.0
- State: in active development, every build is a pre-release${version ? `\n- Newest build: ${version}, published ${date?.slice(0, 10)}` : ""}
- Plugins: written in Rust, run as WebAssembly in a sandbox. Bukkit, Spigot and Paper plugins do not run
- Built in: networks of several servers in one process, sleeping worlds, ranks and permissions, NPCs, holograms, multiple worlds, import of schematics and of vanilla, Spigot and Paper worlds
- Can be switched off for each server, and does not run then: ${SWITCHES.join(", ")}
- Plays like Paper 1.21.8 in: ${PARITY.join(", ")}

## Download

${TARGETS.map((t) => `- [${t.name}](${downloads[t.id]})`).join("\n")}

## Questions and answers

${FAQ.map((f) => `### ${f.question}\n\n${f.answer}${f.link ? ` [${f.link.text}](${f.link.href})` : ""}`).join("\n\n")}

## Documentation

- [Overview](${raw("README.md")}): every guide for owners, plugin authors and contributors
- [Worlds](${raw("worlds.md")}): making, importing and configuring worlds
- [Ranks and permissions](${raw("permissions.md")})
- [NPCs](${raw("npcs.md")}) and [holograms](${raw("holograms.md")})
- [Changing a server while it runs](${raw("reload.md")})
- [Arenas and islands from templates](${raw("instances.md")})
- [Running plugins](${raw("plugins.md")})
- [Plugin SDK reference](${raw("sdk/reference.md")}): everything in one file, read this before writing a plugin
- [Plugin tutorial](${raw("sdk/tutorial.md")})

## Optional

- [Source code](${REPO})
- [Parity report](${LINKS.parity})
- [The Bridge, a complete minigame](${DOCS}/thebridge.md)
- [Discord](${LINKS.discord})
`;
  return new Response(text, { headers: { "Content-Type": "text/plain; charset=utf-8" } });
}
