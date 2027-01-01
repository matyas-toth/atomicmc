import localFont from "next/font/local";

/** Geist from the package `geist`, with the Latin letters and the weights from 400 to 600. That is a third of its size. */
export const Geist = localFont({
  src: "./Geist-Latin.woff2",
  variable: "--font-geist-sans",
  weight: "400 600",
});

/** Only for commands and code further down, so it does not get in the way of the headline. */
export const GeistMono = localFont({
  src: "./GeistMono-Latin.woff2",
  variable: "--font-geist-mono",
  weight: "500",
  preload: false,
  adjustFontFallback: false,
  fallback: ["ui-monospace", "Menlo", "Consolas", "monospace"],
});

/** For what stands in the game. One of its pixels is 0.038 em, so the letters are sharpest at 26.3 px. */
export const GeistPixel = localFont({
  src: "./GeistPixel-Latin.woff2",
  variable: "--font-geist-pixel",
  weight: "400",
  preload: false,
  adjustFontFallback: false,
  fallback: ["ui-monospace", "Menlo", "Consolas", "monospace"],
});
