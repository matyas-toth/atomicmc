# Website

[atomicmc.org](https://atomicmc.org): one page in Next.js and TypeScript.

```sh
npm install
npm run dev
```

## Put it online

It runs with [Railpack](https://railpack.com) on [Coolify](https://coolify.io). Railpack finds everything else by itself: Node from `package.json`, then `npm ci`, `npm run build` and `npm run start`.

| Setting in Coolify | |
| --- | --- |
| Build pack | Railpack |
| Base Directory | `/landing` |
| Output type | Web application, **not** a static site: the download links look for a new build every ten minutes |
| Port | `3000` |
| Domains | `https://atomicmc.org` and `https://www.atomicmc.org`, with **Redirect to non-www** |
| Watch Paths | `landing/**`, so that changes to the server do not deploy the website |

The address is in `src/lib/site.ts`. Links for search engines, link previews and the sitemap are made with it.

Two variables are optional. They have to be there **during the build**.

| Variable | |
| --- | --- |
| `GOOGLE_SITE_VERIFICATION` | The code of Google Search Console, from the method "HTML tag" |
| `BING_SITE_VERIFICATION` | The same of Bing Webmaster Tools |

## Where things are

| File | |
| --- | --- |
| `src/lib/site.ts` | Address, name, headline and description. The title, the share image and everything else take them from here |
| `src/lib/faq.ts` | Questions and answers, for the page, its structured data and `/llms.txt` |
| `src/lib/facts.ts` | Links, and what plays like Paper. Keep it in line with [the parity report](../parity/REPORT.md) |
| `src/lib/release.ts` | Asks GitHub for the newest build every ten minutes, so the downloads always lead to it |
| `src/lib/schema.ts` | Structured data ([schema.org](https://schema.org)) |
| `src/app/opengraph-image.tsx` | The picture in link previews |
| `src/app/llms.txt` | The page in plain text, for AI assistants |
| `src/components/molten` | The light of [the brand kit](../assets/brand/README.md) as a shader. It runs in a worker |

Answers in the FAQ and in the structured data have to be true for the newest build, because search engines and assistants quote them.
