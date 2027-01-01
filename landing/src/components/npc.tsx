"use client";

import { useEffect, useRef, type CSSProperties } from "react";
import styles from "./npc.module.css";

const COLORS: Record<string, string> = {
  H: "#341059",
  h: "#4f2285",
  S: "#f2b48b",
  s: "#dd9570",
  E: "#fffaf0",
  P: "#6b2fb3",
  M: "#b8664f",
  J: "#e98766",
  j: "#dc7a5b",
  W: "#fff0dc",
  w: "#ecd3b8",
  T: "#3d1670",
  t: "#35125f",
  B: "#8b3a7d",
  b: "#6b2a61",
  G: "#ffd9b0",
};

type Faces = { front: string[]; back: string[]; side: string[]; top: string[] };

const fill = (w: number, h: number, c: string) => Array.from({ length: h }, () => c.repeat(w));

const HEAD: Faces = {
  front: ["HHHHHHHH", "HhHHhHHH", "HSSSHHHh", "SSSSSSSH", "SEPSSPES", "SSSssSSS", "sSSMMSSs", "ssSSSSss"],
  back: ["HHHHHHHH", "HhHHHHhH", "HHHhHHHH", "HHHHHHhH", "HhHHHHHH", "HHHHhHHH", "HHsHHHsH", "ssssssss"],
  side: ["HHHHHHHH", "HHhHHHhH", "HHHHHHHS", "HhHHHSSS", "HHHHSSSS", "HHHsSSSS", "HHssSSSs", "sssssSss"],
  top: ["HHhHHHHH", "HHHHHhHH", "HhHHHHHH", "HHHHHHHh", "HHhHHHHH", "HHHHhHHH", "HHHHHHHH", "HhHHHHhH"],
};
const BODY: Faces = {
  front: ["JJSssSJJ", "JJWSSWJJ", "JJWWWWJJ", "JjWWWWjJ", "JJWWWWJJ", "JJWWwWJJ", "JGWWWWGJ", "JJWWwWJJ", "JjWWWWjJ", "JJwWWWJJ", "jJwwwwJj", "TTTGGTTT"],
  back: ["JJJssJJJ", "JJJJJJJJ", "JJJJJJjJ", "JjJGGJJJ", "JJGJJGJJ", "JJJGGJJJ", "JJGJJGJJ", "JJJGGJJJ", "JjJJJJJJ", "JJJJJJjJ", "jJJJJJJj", "TTTTTTTT"],
  side: ["JJJJ", "JJJJ", "JjJJ", "JJJJ", "JJJj", "JJJJ", "JJJJ", "jJJJ", "JJJJ", "JJjJ", "jjJj", "TTTT"],
  top: fill(8, 4, "J"),
};
const ARM: Faces = {
  front: ["JJJJ", "JJJJ", "JJjJ", "JJJJ", "jJJJ", "JJJJ", "JJJj", "GGGG", "SSSS", "SSSS", "SsSS", "sSSs"],
  back: ["JJJJ", "JJJJ", "JjJJ", "JJJJ", "JJJJ", "JJjJ", "JJJJ", "GGGG", "SSSS", "SSsS", "SSSS", "sSSs"],
  side: ["JJJJ", "JjJJ", "JJJJ", "JJJJ", "JJJj", "JJJJ", "jJJJ", "GGGG", "SSSS", "SSSs", "SSSS", "sSSs"],
  top: fill(4, 4, "J"),
};
const LEG: Faces = {
  front: ["TTTT", "TTtT", "TTTT", "TTTT", "tTTT", "TTTT", "TTTT", "TTtT", "BBBB", "BBBB", "BBbB", "bbbb"],
  back: ["TTTT", "TTTT", "TtTT", "TTTT", "TTTT", "TTTt", "TTTT", "TTTT", "BBBB", "BbBB", "BBBB", "bbbb"],
  side: ["TTTT", "TTTT", "TTTT", "TtTT", "TTTT", "TTTT", "TTtT", "TTTT", "BBBB", "BBBB", "BBBB", "bbbb"],
  top: fill(4, 4, "T"),
};

/** One path for each color, which is far less for the browser than one shape for each pixel. */
function Pixels({ rows, colors }: { rows: string[]; colors: Record<string, string> }) {
  const paths: Record<string, string> = {};
  rows.forEach((row, y) => [...row].forEach((c, x) => (paths[c] = `${paths[c] ?? ""}M${x} ${y}h1.02v1.02h-1.02z`)));
  return Object.entries(paths).map(([c, d]) => <path key={c} d={d} fill={colors[c]} />);
}

function Face({ rows, transform, shade, mirror }: { rows: string[]; transform: string; shade: number; mirror?: boolean }) {
  const [w, h] = [rows[0].length, rows.length];
  return (
    <svg
      className={styles.face}
      viewBox={`0 0 ${w} ${h}`}
      shapeRendering="crispEdges"
      aria-hidden
      style={{ "--w": w, "--h": h, transform, filter: `brightness(${shade})` } as CSSProperties}
    >
      <g transform={mirror ? `translate(${w} 0) scale(-1 1)` : undefined}>
        <Pixels rows={rows} colors={COLORS} />
      </g>
    </svg>
  );
}

function Box({ faces, d, style, className }: { faces: Faces; d: number; style: CSSProperties; className?: string }) {
  const w = faces.front[0].length;
  const h = faces.front.length;
  const move = (n: number) => `translateZ(calc(var(--u) * ${n}))`;
  return (
    <div className={`${styles.box} ${className ?? ""}`} style={style}>
      <Face rows={faces.front} shade={1} transform={move(d / 2)} />
      <Face rows={faces.back} shade={0.7} transform={`rotateY(180deg) ${move(d / 2)}`} />
      <Face rows={faces.side} shade={0.74} transform={`rotateY(90deg) ${move(w / 2)}`} mirror />
      <Face rows={faces.side} shade={0.84} transform={`rotateY(-90deg) ${move(w / 2)}`} />
      <Face rows={faces.top} shade={1.12} transform={`rotateX(90deg) ${move(h / 2)}`} />
    </div>
  );
}

/** A player whose head follows the pointer, and whose body comes along when the neck cannot, as `/npc look` does. */
export function Npc({ unit = 10, turn = -18, className }: { unit?: number; turn?: number; className?: string }) {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const el = ref.current!;
    let goal = { yaw: turn - 12, pitch: 4 };
    let [yaw, pitch, body, frame] = [turn, 0, turn, 0];
    const move = (e: PointerEvent) => {
      const at = el.getBoundingClientRect();
      const x = e.clientX - (at.left + at.width / 2);
      const y = e.clientY - (at.top + at.height * 0.14);
      goal = { yaw: (Math.atan2(x, 340) * 180) / Math.PI, pitch: Math.max(-35, Math.min(35, (Math.atan2(y, 420) * 180) / Math.PI)) };
    };
    let seen = false;
    const watch = new IntersectionObserver(([e]) => (seen = e.isIntersecting));
    watch.observe(el);
    const tick = () => {
      frame = requestAnimationFrame(tick);
      if (!seen) return;
      yaw += (goal.yaw - yaw) * 0.12;
      pitch += (goal.pitch - pitch) * 0.12;
      if (Math.abs(yaw - body) > 32) body += (yaw - body) * 0.06;
      el.style.setProperty("--body", `${body}deg`);
      el.style.setProperty("--yaw", `${yaw - body}deg`);
      el.style.setProperty("--pitch", `${-pitch}deg`);
    };
    addEventListener("pointermove", move, { passive: true });
    frame = requestAnimationFrame(tick);
    return () => {
      watch.disconnect();
      removeEventListener("pointermove", move);
      cancelAnimationFrame(frame);
    };
  }, [turn]);

  const at = (w: number, h: number, x: number, y: number): CSSProperties =>
    ({ "--w": w, "--h": h, left: `calc(var(--u) * ${x})`, top: `calc(var(--u) * ${y})` }) as CSSProperties;
  return (
    <div ref={ref} className={`${styles.stage} ${className ?? ""}`} style={{ "--u": `${unit}px`, "--body": `${turn}deg` } as CSSProperties}>
      <div className={styles.figure}>
        <Box faces={HEAD} d={8} style={at(8, 8, 4, 0)} className={styles.head} />
        <Box faces={BODY} d={4} style={at(8, 12, 4, 8)} />
        <Box faces={ARM} d={4} style={at(4, 12, 0, 8)} className={styles.left} />
        <Box faces={ARM} d={4} style={at(4, 12, 12, 8)} className={styles.right} />
        <Box faces={LEG} d={4} style={at(4, 12, 4, 20)} />
        <Box faces={LEG} d={4} style={at(4, 12, 8, 20)} />
      </div>
    </div>
  );
}

/** Hair, its light strands, and eyes of other players. */
const OTHERS = [
  ["#341059", "#4f2285", "#6b2fb3"],
  ["#7a2f2a", "#a04434", "#2f6b4f"],
  ["#f0c27a", "#ffdb9c", "#3d5fa8"],
  ["#3a2418", "#54372a", "#6b4a2f"],
  ["#8b3a7d", "#b0529e", "#2c0f55"],
  ["#d9d2e6", "#ffffff", "#8b3a7d"],
];

/** The face of the figure, for lists of players. `who` picks another one. */
export function Head({ size = 32, who = 0, className }: { size?: number; who?: number; className?: string }) {
  const [hair, strand, eye] = OTHERS[who % OTHERS.length];
  const colors: Record<string, string> = { ...COLORS, H: hair, h: strand, P: eye };
  return (
    <svg
      viewBox="0 0 8 8"
      width={size}
      height={size}
      shapeRendering="crispEdges"
      aria-hidden
      className={className}
      style={{ flex: "none" }}
    >
      <Pixels rows={HEAD.front} colors={colors} />
    </svg>
  );
}
