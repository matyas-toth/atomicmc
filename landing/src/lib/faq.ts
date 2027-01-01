import { LINKS } from "./facts";
import { DOCS } from "./release";

export type Question = { question: string; answer: string; link?: { text: string; href: string } };

/**
 * What people ask before they try another server. Each answer stands on its own, because search engines and assistants
 * quote them one by one. The page, its structured data and /llms.txt all take them from here.
 */
export const FAQ: Question[] = [
  {
    question: "What is AtomicMC?",
    answer:
      "AtomicMC is a free and open source server for Minecraft Java Edition 1.21.8, written from scratch in Rust. One process runs a whole network, such as a lobby, Survival and minigames, and players move between them without reconnecting. Worlds fall asleep when nobody is in them and wake up when somebody joins.",
  },
  {
    question: "How is AtomicMC different from Paper?",
    answer:
      "Paper is a Java server that runs as one process for each server, with a proxy in front if you want a network. AtomicMC is a new server in Rust that has the network built in, together with ranks, permissions, NPCs, holograms and multiple worlds. Its gameplay is compared with Paper 1.21.8 by an automated test suite, and the results are public.",
    link: { text: "Read the parity report", href: LINKS.parity },
  },
  {
    question: "Do Paper, Spigot and Bukkit plugins work on AtomicMC?",
    answer:
      "No, plugins made for Bukkit, Spigot or Paper do not run on AtomicMC. It has its own plugin SDK for Rust. Plugins run in a WebAssembly sandbox, reload while people play, and cannot take the server down when they crash. WorldEdit, anti-cheat, login, economy, shop and scoreboard plugins already exist.",
    link: { text: "See the plugins", href: LINKS.plugins },
  },
  {
    question: "Can I move my existing world to AtomicMC?",
    answer:
      "Yes. AtomicMC imports worlds from single player, vanilla servers, Spigot and Paper with one command, as long as they were saved in Minecraft 1.18 or newer. It also turns .schem, .litematic, .schematic and .nbt files into worlds. Player inventories and datapacks are not taken along.",
    link: { text: "Read how importing works", href: `${DOCS}/worlds.md#from-a-vanilla-world` },
  },
  {
    question: "How do I start a Minecraft server with AtomicMC?",
    answer:
      "Download the file for your system, put it into an empty folder and start it there. On Linux, make it executable first with chmod +x. Then open Minecraft Java Edition 1.21.8 and connect to 127.0.0.1. Turn on online_mode in server.toml before you let people in whom you do not know.",
    link: { text: "Follow the quick start", href: `${LINKS.repo}#quick-start` },
  },
  {
    question: "What does AtomicMC run on?",
    answer:
      "AtomicMC runs on Windows and Linux, on x64 and ARM processors. It is a single program, so you do not have to install Java. On Linux it needs glibc 2.28 or newer.",
  },
  {
    question: "Do I need a proxy like Velocity or BungeeCord?",
    answer:
      "No. A lobby and any number of game servers run in one AtomicMC process behind one address. If you already have a network, AtomicMC can also stand behind a Velocity proxy next to your Paper servers.",
    link: { text: "Set it up behind Velocity", href: `${DOCS}/velocity.md` },
  },
  {
    question: "Is AtomicMC ready for a public server?",
    answer:
      "AtomicMC is in active development and every build is a pre-release. Survival, the Nether, the End, mobs, redstone and combat work today, and small differences to vanilla remain. Try it with a copy of your world first, and keep backups.",
    link: { text: "See the roadmap", href: `${LINKS.repo}/blob/master/ROADMAP.md` },
  },
  {
    question: "What does AtomicMC cost?",
    answer:
      "Nothing. AtomicMC is open source under the MIT license or the Apache License 2.0, whichever you prefer, and you can use it for servers that earn money.",
  },
  {
    question: "Is AtomicMC an official Minecraft product?",
    answer: "No. AtomicMC is an independent project. It is not approved by or associated with Mojang or Microsoft.",
  },
];
