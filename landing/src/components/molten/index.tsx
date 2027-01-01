"use client";

import { useEffect, useRef } from "react";
import { Painter, type Look } from "./painter";
import type { Kind } from "./shader";
import type { Message } from "./worker";

export type { Kind };

type Props = {
  /** The shape of the light. "wisps" is that of the banners. */
  kind?: Kind;
  /** Another number is another arrangement of the light. 0 is that of the banners. */
  seed?: number;
  /** 0 is asleep, 1 is as bright as the banners. Changes fade. */
  glow?: number;
  /** A dark place for text: center and half size, from 0 to 1. */
  calm?: Look["calm"];
  /** How fast the light moves. */
  speed?: number;
  className?: string;
};

type Studio = Pick<Painter, "change" | "remove"> & { add: (id: number, canvas: HTMLCanvasElement, look: Look) => void };

let studio: Studio | undefined;
const numbers = new WeakMap<HTMLCanvasElement, number>();
const given = new WeakSet<HTMLCanvasElement>();
let count = 0;

/** A painter in a worker, or on the page where browsers cannot do that. */
function open(): Studio {
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
  // Safari only has WebGL in workers since it has this, too.
  const able = typeof OffscreenCanvas === "function" && "transferControlToOffscreen" in HTMLCanvasElement.prototype && worksWithWebGL();
  if (!able) return new Painter(document.createElement("canvas"), still);
  const worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
  const send = (message: Message, move: Transferable[] = []) => worker.postMessage(message, move);
  send({ do: "start", still });
  return {
    add(id, canvas, look) {
      if (given.has(canvas)) return send({ do: "add", id, look });
      given.add(canvas);
      const moved = canvas.transferControlToOffscreen();
      send({ do: "add", id, look, canvas: moved }, [moved]);
    },
    change: (id, look) => send({ do: "change", id, look }),
    remove: (id) => send({ do: "remove", id }),
  };
}

/** Safari before 17 has OffscreenCanvas, but only for flat drawings. Asking for a context there would start WebGL here. */
function worksWithWebGL() {
  const safari = /Version\/(\d+).*Safari/.exec(navigator.userAgent);
  return !safari || Number(safari[1]) >= 17;
}

/** The light of the brand banners (`assets/brand/banners`), drawn live: warm shapes over violet, with grain. */
export function Molten({ className, kind = "wisps", seed = 0, glow = 1, calm = [0, 0, 0, 0], speed = 1 }: Props) {
  const ref = useRef<HTMLCanvasElement>(null);
  const look = useRef<Look>({ kind, seed, glow, calm, speed, width: 0, height: 0, ratio: 1, seen: false });
  const shown = useRef<number>(null);

  const key = JSON.stringify([kind, seed, glow, calm, speed]);
  useEffect(() => {
    const change = { kind, seed, glow, calm, speed };
    Object.assign(look.current, change);
    if (shown.current !== null) studio?.change(shown.current, change);
    // The key is all of them, and stays the same for a new array with the same numbers.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  useEffect(() => {
    const canvas = ref.current!;
    if (!numbers.has(canvas)) numbers.set(canvas, count++);
    const id = numbers.get(canvas)!;
    const change = (part: Partial<Look>) => {
      Object.assign(look.current, part);
      if (shown.current !== null) studio?.change(id, part);
    };
    const seen = new IntersectionObserver(([e]) => change({ seen: e.isIntersecting }), { rootMargin: "200px" });
    const size = new ResizeObserver(([e]) => change({ width: e.contentRect.width, height: e.contentRect.height, ratio: devicePixelRatio }));
    seen.observe(canvas);
    size.observe(canvas);
    // Words first, light second.
    const start = () => {
      studio ??= open();
      studio.add(id, canvas, look.current);
      shown.current = id;
    };
    const idle = typeof requestIdleCallback === "function" ? requestIdleCallback(start, { timeout: 600 }) : 0;
    const timer = idle ? undefined : setTimeout(start, 100);
    return () => {
      if (idle) cancelIdleCallback(idle);
      clearTimeout(timer);
      seen.disconnect();
      size.disconnect();
      if (shown.current !== null) studio?.remove(id);
      shown.current = null;
    };
  }, []);

  return <canvas ref={ref} aria-hidden className={className} style={{ background: "#431872" }} />;
}
