import type { MetadataRoute } from "next";
import { getRelease } from "@/lib/release";
import { SITE } from "@/lib/site";

export default async function sitemap(): Promise<MetadataRoute.Sitemap> {
  const { date } = await getRelease();
  return [{ url: `${SITE}/`, lastModified: date, images: [`${SITE}/opengraph-image`] }];
}
