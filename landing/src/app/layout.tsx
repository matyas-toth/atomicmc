import type { Metadata, Viewport } from "next";
import { Geist, GeistMono } from "@/fonts/geist";
import { DESCRIPTION, NAME, SITE, TITLE } from "@/lib/site";
import "./globals.css";

export const metadata: Metadata = {
  metadataBase: new URL(SITE),
  title: { default: TITLE, template: `%s | ${NAME}` },
  description: DESCRIPTION,
  applicationName: NAME,
  category: "Minecraft server software",
  creator: NAME,
  publisher: NAME,
  // Assistants can read the page as plain text.
  alternates: { canonical: "/", types: { "text/plain": [{ url: "/llms.txt", title: "AtomicMC in plain text" }] } },
  openGraph: { type: "website", url: "/", siteName: NAME, title: TITLE, description: DESCRIPTION, locale: "en_US" },
  twitter: { card: "summary_large_image", title: TITLE, description: DESCRIPTION },
  robots: {
    index: true,
    follow: true,
    googleBot: { index: true, follow: true, "max-image-preview": "large", "max-snippet": -1, "max-video-preview": -1 },
  },
  verification: {
    google: process.env.GOOGLE_SITE_VERIFICATION,
    other: process.env.BING_SITE_VERIFICATION ? { "msvalidate.01": process.env.BING_SITE_VERIFICATION } : undefined,
  },
  formatDetection: { telephone: false, address: false, email: false },
};

export const viewport: Viewport = { themeColor: "#fffaf0", colorScheme: "light" };

export default function RootLayout({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en" className={`${Geist.variable} ${GeistMono.variable}`}>
      <body>{children}</body>
    </html>
  );
}
