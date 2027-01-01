import type { Metadata } from "next";
import { Lockup } from "@/components/brand";
import { Molten } from "@/components/molten";
import s from "./page.module.css";

export const metadata: Metadata = { title: "Nothing here", alternates: { canonical: null } };

export default function NotFound() {
  return (
    <main className={s.page}>
      <div className={s.hero}>
        <div className={s.left}>
          <Lockup className={s.logo} />
          <h1>Nobody has built anything here yet.</h1>
          {/* A full load, because there is nothing of the page to keep. */}
          {/* eslint-disable-next-line @next/next/no-html-link-for-pages */}
          <a href="/" className={s.back}>
            Go to the start
          </a>
        </div>
        <div className={s.void}>
          <Molten className={s.fill} kind="eclipse" seed={4} speed={1.5} />
        </div>
      </div>
    </main>
  );
}
