//! Who has registered, and who is logged in.
//!
//! - `account/<name in lower case>` in the storage: an [`Account`]. The password itself is never written down anywhere,
//!   only what Argon2id makes of it.
//! - `in/<player>` in the memory: the connection somebody logged in with. A new connection has another number, so whoever
//!   comes back has to log in again, whatever became of the old one.
//! - `wrong/<name in lower case>` in the memory: attempts that failed lately.

use crate::config::Config;
use crate::words::{tr, tr_with};
use argon2::{Algorithm, Argon2, Params, Version};
use atomic_sdk::fail;
use atomic_sdk::prelude::*;

/// Failed attempts are forgotten after this many milliseconds.
const FORGET: u64 = 10 * 60_000;
/// So many may go wrong before the next ones take longer.
const FREE: u32 = 3;

/// Passwords everybody tries first.
const COMMON: [&str; 24] = [
    "123456", "1234567", "12345678", "123456789", "1234567890", "654321", "password", "password1", "passwort", "qwerty", "qwertz", "qwerty123",
    "azerty", "abc123", "abcdef", "iloveyou", "letmein", "minecraft", "minecraft1", "dragon", "monkey", "asdfgh", "1q2w3e", "help",
];

#[derive(Clone, Serialize, Deserialize)]
pub struct Account {
    /// As it was spelled when it was registered.
    pub name: String,
    pub secret: Secret,
    /// In milliseconds, as [`server::now_ms`].
    pub made: u64,
    pub seen: u64,
}

/// What is left of a password, and how it was made. Accounts from before a change of [`COST`] go on working.
#[derive(Clone, Serialize, Deserialize)]
pub struct Secret {
    salt: String,
    hash: String,
    memory: u32,
    rounds: u32,
}

/// Memory in KiB and rounds, as OWASP recommends them for Argon2id.
const COST: (u32, u32) = (19_456, 2);

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn derive(password: &str, salt: &str, (memory, rounds): (u32, u32)) -> Result<String> {
    let params = Params::new(memory, rounds, 1, Some(32)).map_err(|e| Error::failed(e.to_string()))?;
    let mut out = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt.as_bytes(), &mut out)
        .map_err(|e| Error::failed(e.to_string()))?;
    Ok(hex(&out))
}

/// Takes a while on purpose, so this only runs in a job.
#[derive(Clone, Serialize, Deserialize)]
pub enum Work {
    Make { password: String },
    Check { password: String, secret: Secret },
}

#[derive(Serialize, Deserialize)]
pub enum Done {
    Made(Secret),
    Checked(bool),
}

pub fn work(work: Work) -> Result<Done> {
    Ok(match work {
        Work::Make { password } => {
            let salt = hex(&server::random(16)?);
            let hash = derive(&password, &salt, COST)?;
            Done::Made(Secret { salt, hash, memory: COST.0, rounds: COST.1 })
        }
        Work::Check { password, secret } => {
            let hash = derive(&password, &secret.salt, (secret.memory, secret.rounds))?;
            // As long for a hash that begins right as for any other.
            let differs = hash.bytes().zip(secret.hash.bytes()).fold(0, |all, (a, b)| all | (a ^ b));
            Done::Checked(hash.len() == secret.hash.len() && differs == 0)
        }
    })
}

/// The jobs of this plugin. When too many are under way, one waits for its turn.
#[derive(Clone)]
pub struct Vault(pub Job<Work, Done>);

impl Vault {
    async fn run(&self, work: Work) -> Result<Done> {
        loop {
            match self.0.run(work.clone()).await {
                Err(e) if e.code == ErrorCode::Busy => wait(4).await,
                done => return done,
            }
        }
    }

    pub async fn make(&self, password: String) -> Result<Secret> {
        match self.run(Work::Make { password }).await? {
            Done::Made(secret) => Ok(secret),
            Done::Checked(_) => fail("the job did something else"),
        }
    }

    /// Whether this is the password of an account. Who has been wrong a lot lately waits longer. As there is only one
    /// connection for a name, nobody can try several passwords at once.
    pub async fn check(&self, account: &Account, password: String) -> Result<bool> {
        let key = format!("wrong/{}", account.name.to_lowercase());
        let now = server::now_ms();
        // It counts as wrong until it is right, so that leaving early does not help.
        let before = memory::transaction(|tx| {
            let (count, since): (u32, u64) = tx.get(&key)?.filter(|(_, since)| now < since + FORGET).unwrap_or((0, now));
            tx.set(&key, &(count + 1, since))?;
            Ok(count)
        })?;
        let slower = before.saturating_sub(FREE - 1).min(5) * 20;
        if slower > 0 {
            wait(slower).await;
        }
        let right = matches!(self.run(Work::Check { password, secret: account.secret.clone() }).await?, Done::Checked(true));
        if right {
            memory::remove(&key)?;
        }
        Ok(right)
    }
}

fn key(name: &str) -> String {
    format!("account/{}", name.to_lowercase())
}

pub fn find(name: &str) -> Result<Option<Account>> {
    storage::get(&key(name))
}

/// Fails if somebody was faster.
pub fn create(name: &str, secret: Secret) -> Result<()> {
    let now = server::now_ms();
    storage::transaction(|tx| {
        if tx.get::<Account>(&key(name))?.is_some() {
            return fail("This name is registered already");
        }
        tx.set(&key(name), &Account { name: name.into(), secret: secret.clone(), made: now, seen: now })
    })
}

/// Another password, or only another time they were here.
pub fn update(name: &str, secret: Option<Secret>) -> Result<()> {
    storage::transaction(|tx| {
        let Some(mut account) = tx.get::<Account>(&key(name))? else { return fail("This name is not registered") };
        account.seen = server::now_ms();
        account.secret = secret.clone().unwrap_or(account.secret);
        tx.set(&key(name), &account)
    })
}

/// Whether there was one.
pub fn forget(name: &str) -> Result<bool> {
    let was = find(name)?.is_some();
    storage::remove(&key(name))?;
    memory::remove(&format!("wrong/{}", name.to_lowercase()))?;
    Ok(was)
}

/// What is wrong with a password for this name.
pub fn weakness(config: &Config, name: &str, password: &str) -> Option<String> {
    let length = password.chars().count();
    let lower = password.to_lowercase();
    if length < config.min_length {
        Some(tr_with("Too short: at least {} characters", config.min_length))
    } else if length > config.max_length {
        Some(tr_with("Too long: at most {} characters", config.max_length))
    } else if lower == name.to_lowercase() {
        Some(tr("Your name is no good password"))
    } else if COMMON.contains(&lower.as_str()) || lower.chars().all(|c| lower.starts_with(c)) {
        Some(tr("Too easy to guess. Take another one"))
    } else {
        None
    }
}

fn session(player: &Player) -> String {
    format!("in/{}", player.id)
}

pub fn is_in(player: &Player) -> bool {
    let connection = player.info().map_or(0, |i| i.connection);
    connection != 0 && memory::get(&session(player)).ok().flatten() == Some(connection)
}

/// From now on they are who they say.
pub fn let_in(player: &Player) -> Result<()> {
    memory::set(&session(player), &player.info()?.connection)?;
    player.hold_name(true)
}

pub fn put_out(player: &Player) -> Result<()> {
    memory::remove(&session(player))?;
    player.hold_name(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weak_passwords_are_refused() {
        let config = Config::default();
        let bad = |password: &str| weakness(&config, "Alice", password).is_some();
        for password in ["", "short", "123456", "MineCraft", "aaaaaaaa", &"x1".repeat(33)] {
            assert!(bad(password), "{password}");
        }
        assert!(weakness(&config, "Notch99", "notch99").is_some());
        for password in ["correct-horse", "p@ss!w0rd", "жёлтый кот", "alice's cat"] {
            assert!(!bad(password), "{password}");
        }
    }

    #[test]
    fn a_hash_only_fits_its_password_and_salt() {
        // Cheap parameters, because tests are not optimized.
        let cost = (64, 1);
        let hash = derive("correct-horse", "00112233445566778899aabbccddeeff", cost).unwrap();
        assert_eq!(hash.len(), 64);
        assert_eq!(hash, derive("correct-horse", "00112233445566778899aabbccddeeff", cost).unwrap());
        assert_ne!(hash, derive("correct-horsf", "00112233445566778899aabbccddeeff", cost).unwrap());
        assert_ne!(hash, derive("correct-horse", "10112233445566778899aabbccddeeff", cost).unwrap());
    }
}
