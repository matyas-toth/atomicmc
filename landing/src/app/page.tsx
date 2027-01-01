import { Lockup, Mark } from "@/components/brand";
import { Holo } from "@/components/holo";
import { CheckIcon } from "@/components/icons";
import { Molten, type Kind } from "@/components/molten";
import { Npc } from "@/components/npc";
import { MINER, Rust } from "@/components/rust";
import { Minecraftia } from "@/fonts/minecraftia";
import { LINKS, PARITY } from "@/lib/facts";
import { FAQ } from "@/lib/faq";
import { getRelease } from "@/lib/release";
import { schema } from "@/lib/schema";
import { HEADLINE } from "@/lib/site";
import { Downloads, Keys, Plugins, Switches } from "./parts";
import s from "./page.module.css";

const LIGHTS: Kind[] = ["wisps", "dunes", "eclipse", "folds", "ripples", "flow"];

function Links({ label }: { label: string }) {
  return (
    <nav className={s.links} aria-label={label}>
      <a href={LINKS.docs}>Docs</a>
      <a href={LINKS.sdk}>Plugins</a>
      <a href={LINKS.repo}>GitHub</a>
      <a href={LINKS.discord}>Discord</a>
    </nav>
  );
}

export default async function Home() {
  const release = await getRelease();
  const { downloads } = release;
  return (
    <div className={`${s.page} ${Minecraftia.variable}`}>
      <script
        type="application/ld+json"
        dangerouslySetInnerHTML={{ __html: JSON.stringify(schema(release)).replace(/</g, "\u003c") }}
      />
      <header className={s.hero}>
        <div className={s.left}>
          <Lockup className={s.logo} />
          <h1>{HEADLINE}.</h1>
          <Links label="Main" />
        </div>
        <Downloads links={downloads} />
      </header>

      <main>
        <section className={s.section}>
          <h2>Keep as many worlds as you like, because the empty ones fall asleep</h2>
          <Keys />
        </section>

        <section className={s.section}>
          <h2>The things you used to install are already inside</h2>
          <ul className={s.inside}>
            <li>
              <Molten className={s.fill} kind="eclipse" seed={4} calm={[0.5, 0.45, 0.42, 0.3]} />
              <div>
                <Npc unit={7} />
              </div>
              <h3>NPCs</h3>
            </li>
            <li>
              <Molten className={s.fill} kind="dunes" seed={13} calm={[0.5, 0.42, 0.5, 0.22]} />
              <div className={s.holos}>
                <Holo text="Top players" effect="gradient" />
                <Holo text="1. Alice" />
                <Holo text="2. Bob" />
                <Holo text="3. Dave" />
                <Holo text="Click for more" effect="wave" />
              </div>
              <h3>Holograms</h3>
            </li>
            <li>
              <Molten className={s.fill} kind="folds" seed={6} calm={[0.5, 0.42, 0.5, 0.25]} />
              <div className={s.ranks}>
                <p>
                  <b style={{ color: "#ff9f5a" }}>Admin</b> Alice
                </p>
                <p>
                  <b style={{ color: "#8dffa0" }}>Mod</b> Bob
                </p>
                <p>
                  <b style={{ color: "#ffe08a" }}>VIP</b> Dave
                </p>
                <p>Carol</p>
              </div>
              <h3>Ranks</h3>
            </li>
            <li>
              <Molten className={s.fill} kind="ripples" seed={19} calm={[0.5, 0.42, 0.5, 0.25]} />
              <div>
                <p>.schem</p>
                <p>.litematic</p>
                <p>.schematic</p>
                <p>.nbt</p>
                <p>level.dat</p>
              </div>
              <h3>World import</h3>
            </li>
          </ul>
        </section>

        <section className={s.parity}>
          <h2>It plays like Paper</h2>
          <ul>
            {PARITY.map((name) => (
              <li key={name}>
                <CheckIcon />
                <span>{name}</span>
              </li>
            ))}
          </ul>
        </section>

        <section className={s.section}>
          <h2>Switch off what a world does not need and it stops running</h2>
          <Switches />
        </section>

        <section className={s.section}>
          <h2>Six plugins you can take as they are</h2>
          <Plugins />
        </section>

        <section className={s.write}>
          <div>
            <h2>Write your own in Rust and reload it while people play</h2>
            <a href={LINKS.sdk}>Read the plugin SDK</a>
          </div>
          <Rust code={MINER} className={s.rust} />
        </section>

        <section id="faq" className={s.faq}>
          <h2>What server owners ask first</h2>
          <div>
            {FAQ.map((f, i) => (
              <details key={f.question} open={i === 0}>
                <summary>
                  <h3>{f.question}</h3>
                </summary>
                <p>{f.answer}</p>
                {f.link && <a href={f.link.href}>{f.link.text}</a>}
              </details>
            ))}
          </div>
        </section>
      </main>

      <div className={s.end} aria-hidden>
        {[31, 32, 33, 34, 35, 36, 37, 38, 39].map((seed, i) => (
          <div key={seed}>
            <Molten className={s.fill} kind={LIGHTS[i % 6]} seed={seed} calm={[0.5, 0.5, 0.5, 0.16]} speed={1.5} />
            <Mark />
          </div>
        ))}
      </div>

      <footer className={s.footer}>
        <h2>Start yours tonight</h2>
        <Downloads links={downloads} small />
        <Links label="Footer" />
      </footer>
    </div>
  );
}
