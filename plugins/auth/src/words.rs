//! What players get to read, in the language of the server. `[plugin.auth.config.texts]` has another text for an English
//! one, such as `"Wrong password" = "Hibás jelszó"`. What is not there stays English.

use atomic_sdk::fail;
use atomic_sdk::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeMap;

thread_local! {
    static WORDS: RefCell<BTreeMap<String, String>> = RefCell::default();
}

/// Everything that can have another text. `{}` stands for a name or a number.
pub const ALL: &[&str] = &[
    "/login <password>",
    "/register <password> <password>",
    "1 second",
    "{} seconds",
    "A password cannot have spaces",
    "Checking your password …",
    "Choose a password with",
    "Click to type it",
    "Join with exactly this spelling.",
    "LOG IN",
    "LOGGED IN",
    "Log in",
    "Log in first",
    "Log in with",
    "New players cannot register right now",
    "One moment …",
    "Password",
    "REGISTER",
    "Register",
    "Something went wrong. Try again",
    "Take one you use nowhere else.",
    "That is not your old password",
    "The same again",
    "The lobby is not available right now. Trying again …",
    "The two passwords are not the same",
    "This name is registered as",
    "Too easy to guess. Take another one",
    "Too long: at most {} characters",
    "Too short: at least {} characters",
    "Type /changepassword <old password> <new password>",
    "Type your password twice",
    "Type {}",
    "Type {}, with the slash",
    "Welcome back!",
    "Welcome back, {}!",
    "Welcome, {}!",
    "Wrong password, too many times.\nIf you forgot it, ask the team of this server.",
    "Wrong password. One attempt left",
    "Wrong password. {} attempts left",
    "You are logged in already",
    "You are registered!",
    "You have an account already. Type {}",
    "You have no account any more. Join again to register",
    "You have no account yet. Type {}",
    "You have to log in, but that is not possible right now",
    "You have {} to log in",
    "You have {} to register",
    "You took too long to log in.\nJoin again to try once more.",
    "Your account cannot be read right now. Try again in a moment",
    "Your name is no good password",
    "Your password has no spaces",
    "Your password is changed",
];

/// Take over what the owner of the server wrote.
pub fn learn(words: &BTreeMap<String, String>) -> Result<()> {
    if let Some(unknown) = words.keys().find(|k| !ALL.contains(&k.as_str())) {
        return fail(format!("texts: there is no text {unknown:?}"));
    }
    if let Some((text, _)) = words.iter().find(|(k, v)| k.matches("{}").count() != v.matches("{}").count()) {
        return fail(format!("texts: the text for {text:?} needs the same number of {{}}"));
    }
    WORDS.with_borrow_mut(|w| w.clone_from(words));
    Ok(())
}

pub fn tr(text: &str) -> String {
    WORDS.with_borrow(|w| w.get(text).cloned()).unwrap_or_else(|| text.into())
}

pub fn tr_with(text: &str, what: impl std::fmt::Display) -> String {
    tr(text).replacen("{}", &what.to_string(), 1)
}
