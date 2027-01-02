//! Money that follows players through the Network, and a small wallet for other plugins (see `economy-api`).
//!
//! Every Instance runs a copy of this plugin. The balances are in the storage all of them share, and change in
//! transactions, so two Instances never spend the same coin.

use atomic_sdk::prelude::*;
use atomic_sdk::{Caller, fail};
use economy_api::{BALANCE, BALANCES, Change, DEPOSIT, WITHDRAW, money};

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    /// What everybody begins with.
    starting_balance: u64,
    /// Plugins that may take and give money.
    wallets: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self { starting_balance: 100, wallets: Vec::new() }
    }
}

/// More than this makes no sense, and leaves room to add.
const MOST: u64 = 1_000_000_000_000;

fn key(player: PlayerId) -> String {
    format!("balance/{player}")
}

fn balance(start: u64, player: PlayerId) -> Result<u64> {
    Ok(storage::get(&key(player))?.unwrap_or(start))
}

/// Move money in one step. `None` is the bank, which has as much as it likes. Gives back what the first one has left,
/// or what the second one has if there is no first.
fn pay(start: u64, from: Option<PlayerId>, to: Option<PlayerId>, amount: u64) -> Result<u64> {
    if from == to {
        return fail("That is the same person");
    }
    storage::transaction(|tx| {
        let mut left = None;
        if let Some(from) = from {
            let has = tx.get(&key(from))?.unwrap_or(start);
            let Some(rest) = has.checked_sub(amount) else {
                return fail(format!("{} is not enough. You need {}", money(has), money(amount)));
            };
            tx.set(&key(from), &rest)?;
            left = Some(rest);
        }
        if let Some(to) = to {
            let has: u64 = tx.get(&key(to))?.unwrap_or(start);
            let sum = has.saturating_add(amount);
            if sum > MOST {
                return fail("Nobody can have that much");
            }
            tx.set(&key(to), &sum)?;
            left.get_or_insert(sum);
        }
        Ok(left.unwrap_or(0))
    })
}

fn setup(app: &mut App) -> Result<()> {
    let Config { starting_balance: start, wallets } = app.config()?;

    app.permission("economy.balance", "See your own money", Access::Everyone);
    app.permission("economy.balance.others", "See the money of others", Access::Granted);
    app.permission("economy.pay", "Send money", Access::Everyone);
    app.permission("economy.admin", "Give, take and set money", Access::Granted);

    app.command("balance")
        .alias("bal")
        .about("How much money you have")
        .permission("economy.balance")
        .console()
        .arg(arg::known_player("player").optional())
        .run(move |cx, (other,)| {
            let who = match other {
                Some(other) if other.id != cx.player.id => {
                    if !cx.player.has("economy.balance.others") {
                        return fail("You can only see your own money");
                    }
                    other
                }
                None if cx.player.is_console() => return fail("Say whose money: balance <player>"),
                _ => cx.player.clone(),
            };
            cx.reply(format!("{} has {}", who.name, money(balance(start, who.id)?)));
            Ok(())
        });

    app.command("pay")
        .about("Send money to somebody")
        .permission("economy.pay")
        .arg(arg::known_player("player"))
        .arg(arg::integer("amount").min(1).max(MOST as i64))
        .run(move |cx, (to, amount)| {
            let amount = amount as u64;
            let left = pay(start, Some(cx.player.id), Some(to.id), amount)?;
            cx.reply(format!("You sent {} to {}. You have {} left", money(amount), to.name, money(left)));
            // Only heard when both are in the same Instance.
            to.tell(format!("{} sent you {}", cx.player.name, money(amount)));
            Ok(())
        });

    app.command("eco").about("Change the money of others").permission("economy.admin").console().group(|eco| {
        let amount = || arg::integer("amount").min(0).max(MOST as i64);
        eco.command("give").arg(arg::known_player("player")).arg(amount()).run(move |cx, (to, amount)| {
            let now = pay(start, None, Some(to.id), amount as u64)?;
            cx.reply(format!("{} has {} now", to.name, money(now)));
            Ok(())
        });
        eco.command("take").arg(arg::known_player("player")).arg(amount()).run(move |cx, (from, amount)| {
            let now = pay(start, Some(from.id), None, amount as u64)?;
            cx.reply(format!("{} has {} now", from.name, money(now)));
            Ok(())
        });
        eco.command("set").arg(arg::known_player("player")).arg(amount()).run(|cx, (who, amount)| {
            storage::set(&key(who.id), &(amount as u64))?;
            cx.reply(format!("{} has {} now", who.name, money(amount as u64)));
            Ok(())
        });
    });

    app.export(&BALANCE, move |_, player| balance(start, player));
    app.export(&BALANCES, move |_, players| players.into_iter().map(|p| balance(start, p)).collect());

    let allowed = move |caller: &Caller| match wallets.contains(&caller.plugin) {
        true => Ok(()),
        false => fail(format!(
            "The plugin {} may not touch money. Add it to `wallets` in the configuration of economy",
            caller.plugin
        )),
    };
    let may = allowed.clone();
    app.export(&WITHDRAW, move |caller, Change { player, amount }| {
        may(caller)?;
        pay(start, Some(player), None, amount)
    });
    app.export(&DEPOSIT, move |caller, Change { player, amount }| {
        allowed(caller)?;
        pay(start, None, Some(player), amount)
    });
    Ok(())
}

atomic_sdk::plugin!(setup);
