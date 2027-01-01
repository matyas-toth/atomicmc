import type { MetadataRoute } from "next";
import { DESCRIPTION, NAME, TITLE } from "@/lib/site";

export default function manifest(): MetadataRoute.Manifest {
  return {
    name: TITLE,
    short_name: NAME,
    description: DESCRIPTION,
    start_url: "/",
    display: "browser",
    background_color: "#fffaf0",
    theme_color: "#4a1a7c",
    icons: [
      { src: "/icon-192.png", sizes: "192x192", type: "image/png" },
      { src: "/icon-512.png", sizes: "512x512", type: "image/png" },
      { src: "/icon-512.png", sizes: "512x512", type: "image/png", purpose: "maskable" },
    ],
  };
}
