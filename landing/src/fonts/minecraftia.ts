import localFont from "next/font/local";

/**
 * Minecraftia by Andrew Tyler. Eight of its pixels are one em, so they are only square at 8, 16, 24 px and so on.
 * Its letters stand far above the line, and the two overrides bring them back to the middle.
 */
export const Minecraftia = localFont({
  src: "./Minecraftia-Regular.woff2",
  variable: "--font-minecraftia",
  weight: "400",
  adjustFontFallback: false,
  preload: false,
  declarations: [
    { prop: "ascent-override", value: "212.5%" },
    { prop: "descent-override", value: "0%" },
    { prop: "line-gap-override", value: "0%" },
  ],
});
