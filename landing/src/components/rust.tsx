/** The plugin of the SDK tutorial (`docs/sdk/tutorial.md`), which the tests of the documentation compile. */
export const MINER = `use atomic_sdk::prelude::*;

fn setup(app: &mut App) -> Result<()> {
    app.after::<BlockBreak>(|e| {
        if e.block.is("diamond_ore") {
            let _ = e.player.give(Item::new("emerald"));
            e.player.action_bar(Text::new("+1 emerald").green());
        }
    });
    Ok(())
}

atomic_sdk::plugin!(setup);`;

const TOKENS = /("[^"]*")|\b(use|fn|let|mut|if|Ok)\b|\b([A-Z]\w*)\b|(\w+)(?=\(|!|::<)/g;

/** Rust with colors: --string, --word, --type and --call. */
export function Rust({ code, className }: { code: string; className?: string }) {
  const parts: React.ReactNode[] = [];
  let end = 0;
  for (const m of code.matchAll(TOKENS)) {
    parts.push(code.slice(end, m.index));
    const color = m[1] ? "--string" : m[2] ? "--word" : m[3] ? "--type" : "--call";
    parts.push(
      <span key={m.index} style={{ color: `var(${color})` }}>
        {m[0]}
      </span>,
    );
    end = m.index + m[0].length;
  }
  parts.push(code.slice(end));
  return (
    <pre className={className}>
      <code>{parts}</code>
    </pre>
  );
}
