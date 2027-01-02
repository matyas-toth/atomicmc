//! Files the owner of the server keeps for this plugin, in a folder next to its `.wasm` that has the same name:
//! `plugins/shop.wasm` reads from `plugins/shop/`. Since 1.12.
//!
//! It is the right place for content, such as a hundred items, that would be too much for the configuration. The server
//! reads them when it loads the plugin, so a copy gets them without a look at the disk. After a change, `plugins reload`
//! or `network reload` loads the plugin anew; if a file has a mistake and the setup fails, the one that runs stays.
//!
//! ```
//! # use atomic_sdk::prelude::*;
//! #[derive(Deserialize)]
//! struct Fish { name: String, price: u32 }
//!
//! # fn f() -> Result<()> {
//! for path in files::list("fish/")? {
//!     let fish: Fish = files::table(&path)?;
//!     info!("{} costs {}", fish.name, fish.price);
//! }
//! # Ok(())
//! # }
//! ```

use crate::Result;
use crate::rt::ask;
use atomic_plugin_api::{Error, ErrorCode, Request};
use serde::de::DeserializeOwned;

/// The text of a file, such as `welcome.txt`.
pub fn text(path: &str) -> Result<String> {
    ask(&Request::File { path: path.into(), table: false })
}

/// What a `.toml` or `.json` file says, in a type of the plugin.
pub fn table<T: DeserializeOwned>(path: &str) -> Result<T> {
    let value: serde_json::Value = ask(&Request::File { path: path.into(), table: true })?;
    T::deserialize(value).map_err(|e| Error::new(ErrorCode::Invalid, format!("{path}: {e}")))
}

/// The paths of all files that begin like this, in order. `""` is all of them.
pub fn list(prefix: &str) -> Result<Vec<String>> {
    ask(&Request::Files { prefix: prefix.into() })
}
