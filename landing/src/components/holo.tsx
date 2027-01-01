import type { CSSProperties } from "react";
import styles from "./holo.module.css";

type Effect = "gradient" | "wave";

/** A line of a hologram with one of the effects that `/holo` knows. */
export function Holo({ text, effect, className }: { text: string; effect?: Effect; className?: string }) {
  const letters = [...text];
  return (
    <span className={`${styles.line} ${effect ? styles[effect] : ""} ${className ?? ""}`} role="img" aria-label={text}>
      {letters.map((letter, i) => (
        <span key={i} aria-hidden style={{ "--i": i, "--p": i / Math.max(letters.length - 1, 1), "--n": letters.length } as CSSProperties}>
          {letter === " " ? " " : letter}
        </span>
      ))}
    </span>
  );
}
