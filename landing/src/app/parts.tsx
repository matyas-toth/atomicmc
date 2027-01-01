"use client";

import { useEffect, useRef, useState } from "react";
import { OsIcon } from "@/components/icons";
import { Molten, type Kind } from "@/components/molten";
import { Head } from "@/components/npc";
import { LINKS, SWITCHES } from "@/lib/facts";
import { TARGETS, type Downloads as Links } from "@/lib/release";
import { useTarget } from "@/lib/use-target";
import s from "./page.module.css";

const SYSTEMS: Kind[] = ["wisps", "folds", "eclipse", "ripples"];

/** Every slice downloads the server for its system. The widest one is the system of whoever looks. */
export function Downloads({ links, small }: { links: Links; small?: boolean }) {
  const [target, setTarget] = useTarget();
  return (
    <div className={small ? s.again : s.downloads}>
      {TARGETS.map((t, i) => (
        <a key={t.id} href={links[t.id]} aria-label={`Download for ${t.name}`} data-on={t.id === target} onPointerEnter={() => setTarget(t.id)} onFocus={() => setTarget(t.id)}>
          <Molten className={s.fill} kind={SYSTEMS[i]} seed={i * 7} glow={t.id === target ? 1.05 : 0.6} calm={small ? [0.1, 0.25, 0.3, 0.5] : [0.5, 0.94, 0.9, 0.16]} speed={1.5} />
          <OsIcon os={t.os} />
          <span>{t.id === target ? `Download for ${t.name}` : t.name}</span>
        </a>
      ))}
    </div>
  );
}

const WORLDS = ["Lobby", "Survival", "Skyblock", "BedWars", "Creative", "Hardcore", "Parkour", "The Bridge", "Museum", "Build server"];

const LIGHTS: Kind[] = ["dunes", "wisps", "eclipse", "folds", "ripples", "flow"];

/** Worlds as keys of a piano: they wake under the pointer and fall asleep behind it. */
export function Keys() {
  const [awake, setAwake] = useState<Record<number, boolean>>({ 1: true, 2: true, 7: true });
  const timers = useRef<Record<number, ReturnType<typeof setTimeout>>>({});
  useEffect(() => () => Object.values(timers.current).forEach(clearTimeout), []);
  const wake = (i: number) => {
    clearTimeout(timers.current[i]);
    setAwake((a) => ({ ...a, [i]: true }));
  };
  const leave = (i: number) => {
    timers.current[i] = setTimeout(() => setAwake((a) => ({ ...a, [i]: false })), 900);
  };
  return (
    <ul className={s.keys}>
      {WORLDS.map((name, i) => (
        <li key={name} data-on={!!awake[i]} onPointerEnter={() => wake(i)} onPointerLeave={() => leave(i)}>
          <Molten className={s.fill} kind={LIGHTS[i % 6]} seed={i + 2} glow={awake[i] ? 1.1 : 0} />
          {awake[i] && <Head size={30} who={i} />}
          <span>{name}</span>
        </li>
      ))}
    </ul>
  );
}

export function Switches() {
  const [off, setOff] = useState<string[]>(["Weather", "Mob AI", "World generation"]);
  return (
    <ul className={s.switches}>
      {SWITCHES.map((name, i) => {
        const on = !off.includes(name);
        return (
          <li key={name}>
            <button role="switch" aria-checked={on} aria-label={name} onClick={() => setOff(on ? [...off, name] : off.filter((o) => o !== name))}>
              <span>
                <Molten className={s.fill} kind={LIGHTS[(i + 3) % 6]} seed={i + 41} glow={on ? 1 : 0.1} />
              </span>
              <em>{name}</em>
            </button>
          </li>
        );
      })}
    </ul>
  );
}

const PLUGINS = [
  {
    name: "WorldEdit",
    show: (
      <pre>
        {"//wand\n//replace dirt 50%stone,50%andesite\n//sphere glowstone 12\n//smooth 5\n//schem save castle\n//undo"}
      </pre>
    ),
  },
  {
    name: "Anti-cheat",
    show: (
      <pre>
        {"[Anticheat] Steve failed Fly B x12:\nstays in the air instead of falling\n\n[Anticheat] Steve failed Jesus A x3:\nwalks on water or lava"}
      </pre>
    ),
  },
  {
    name: "The Bridge",
    // eslint-disable-next-line @next/next/no-img-element
    show: <img src="/bridge.webp" alt="One of its maps, two islands with a bridge between them" width={1078} height={737} loading="lazy" decoding="async" />,
  },
  { name: "Login", show: <pre>{"/register <password> <password>\n/login <password>\n/changepassword <old> <new>"}</pre> },
  { name: "Economy", show: <pre>{"/balance\n/pay Alice 250\n/shop\n/eco give Bob 1000"}</pre> },
  { name: "Profiler", show: <pre>{"/tps\n/mspt\n/profiler 60\n/usagebar"}</pre> },
];

export function Plugins() {
  const [open, setOpen] = useState(0);
  return (
    <div className={s.plugins}>
      {PLUGINS.map((p, i) => (
        <a key={p.name} href={LINKS.plugins} data-on={i === open} onPointerEnter={() => setOpen(i)} onFocus={() => setOpen(i)}>
          <Molten className={s.fill} kind={LIGHTS[(i + 1) % 6]} seed={i * 5 + 51} glow={i === open ? 1 : 0.6} calm={i === open ? [0.28, 0.32, 0.5, 0.5] : undefined} />
          <div>{p.show}</div>
          <h3>{p.name}</h3>
        </a>
      ))}
    </div>
  );
}
