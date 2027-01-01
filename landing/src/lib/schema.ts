import { LINKS, PARITY } from "./facts";
import { FAQ } from "./faq";
import { REPO, type Release } from "./release";
import { DESCRIPTION, HEADLINE, NAME, SITE, TITLE } from "./site";

const LICENSES = [`${REPO}/blob/master/LICENSE-MIT`, `${REPO}/blob/master/LICENSE-APACHE`];

/** What the page is about, for machines (https://schema.org). It only says what the page or the repository says, too. */
export function schema({ downloads, version, date }: Release) {
  const id = (name: string) => `${SITE}/#${name}`;
  return {
    "@context": "https://schema.org",
    "@graph": [
      {
        "@type": "Organization",
        "@id": id("organization"),
        name: NAME,
        url: `${SITE}/`,
        logo: { "@type": "ImageObject", url: `${SITE}/logo.png`, width: 512, height: 512 },
        sameAs: [LINKS.repo, LINKS.discord],
      },
      {
        "@type": "WebSite",
        "@id": id("website"),
        name: NAME,
        alternateName: ["Atomic MC", "AtomicMC server"],
        url: `${SITE}/`,
        description: HEADLINE,
        inLanguage: "en",
        publisher: { "@id": id("organization") },
      },
      {
        "@type": "WebPage",
        "@id": id("webpage"),
        url: `${SITE}/`,
        name: TITLE,
        description: DESCRIPTION,
        inLanguage: "en",
        isPartOf: { "@id": id("website") },
        about: { "@id": id("software") },
        mainEntity: { "@id": id("software") },
        primaryImageOfPage: { "@type": "ImageObject", url: `${SITE}/opengraph-image`, width: 1200, height: 630 },
        ...(date && { dateModified: date }),
      },
      {
        "@type": "SoftwareApplication",
        "@id": id("software"),
        name: NAME,
        description: DESCRIPTION,
        url: `${SITE}/`,
        image: `${SITE}/opengraph-image`,
        applicationCategory: "GameApplication",
        applicationSubCategory: "Minecraft server software",
        operatingSystem: "Windows, Linux",
        processorRequirements: "x64 or ARM64",
        softwareRequirements: "Minecraft Java Edition 1.21.8 to play",
        ...(version && { softwareVersion: version }),
        ...(date && { dateModified: date }),
        downloadUrl: Object.values(downloads),
        releaseNotes: `${REPO}/releases`,
        softwareHelp: { "@type": "CreativeWork", url: LINKS.docs },
        license: LICENSES,
        isAccessibleForFree: true,
        offers: { "@type": "Offer", price: "0", priceCurrency: "USD" },
        featureList: [
          "A whole network in one process behind one address",
          "Worlds that sleep while nobody is in them",
          "NPCs and holograms",
          "Ranks and permissions",
          "Import of vanilla, Spigot and Paper worlds and of schematics",
          "Settings that change while people play",
          "Sandboxed plugins in Rust and WebAssembly",
          ...PARITY.map((name) => `${name} like on Paper 1.21.8`),
        ],
        publisher: { "@id": id("organization") },
      },
      {
        "@type": "SoftwareSourceCode",
        "@id": id("source"),
        name: NAME,
        codeRepository: REPO,
        programmingLanguage: "Rust",
        license: LICENSES,
        targetProduct: { "@id": id("software") },
      },
      {
        "@type": "FAQPage",
        "@id": id("faq"),
        isPartOf: { "@id": id("webpage") },
        inLanguage: "en",
        mainEntity: FAQ.map((f) => ({
          "@type": "Question",
          name: f.question,
          acceptedAnswer: { "@type": "Answer", text: f.answer },
        })),
      },
    ],
  };
}
