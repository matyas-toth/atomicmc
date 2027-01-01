import type { MetadataRoute } from "next";
import { SITE } from "@/lib/site";

/** Everybody may read everything, the crawlers of AI assistants included. */
export default function robots(): MetadataRoute.Robots {
  return { rules: { userAgent: "*", allow: "/" }, sitemap: `${SITE}/sitemap.xml` };
}
