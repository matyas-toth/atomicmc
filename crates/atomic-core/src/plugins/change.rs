//! Loading, unloading and reloading plugins while the server runs, all of them or a single one.
//!
//! Loading and unloading one also changes the configuration, so it stays that way after a restart: a file has the list
//! `plugins` of what is installed there, and the list `plugins_off` of what does not run there, wherever it is
//! installed. Unloading only touches the second one, so settings and the order of plugins are kept.

use super::{Map, Plugin, PluginConfig, PluginHost, Set};
use crate::layout::{Configured, Edited, Layout};
use crate::messages::{Message, Name, joined, say};
use crate::permissions::{At, PLUGINS, Place};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use uuid::Uuid;

/// What to do with a single plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Load,
    Unload,
    Reload,
}

/// The names in one configuration file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lists {
    pub on: Vec<String>,
    pub off: Vec<String>,
}

/// Every configuration file that says something about plugins.
pub type AllLists = BTreeMap<At, Lists>;

const ON: &str = "plugins";
const OFF: &str = "plugins_off";

/// A name that comes into a list of a file, or leaves it.
struct Edit {
    at: At,
    list: &'static str,
    add: bool,
}

/// The file with that change. Everything else in it stays as the owner has it.
fn edited(source: &str, name: &str, list: &str, add: bool) -> Result<String, String> {
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut document: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let entry = document.entry(list).or_insert_with(|| toml_edit::value(toml_edit::Array::new()));
    let array = entry.as_array_mut().ok_or(format!("{list} must be a list"))?;
    let there = |v: &toml_edit::Value| v.as_str() == Some(name);
    if add && !array.iter().any(there) {
        array.push(name);
    } else if !add {
        array.retain(|v| !there(v));
    }
    if list == OFF && array.is_empty() {
        document.remove(list);
    }
    let text = document.to_string().replace("\r\n", "\n");
    Ok(if source.contains("\r\n") { text.replace('\n', "\r\n") } else { text })
}

impl PluginHost {
    /// Remember what the files say, for [`Layout::switched_off`].
    pub(crate) fn know(&self, lists: AllLists) {
        *self.lists.lock() = lists;
    }

    /// Plugins that run in an Instance.
    pub(crate) fn running(&self, place: &Place) -> Vec<String> {
        let set = self.set();
        let mut names: Vec<String> = set.plugins.iter().filter(|p| p.config.reaches(place)).map(|p| p.config.name.clone()).collect();
        names.sort();
        names
    }

    /// A place is gone for good, and with it what was switched off there. `loading` is held meanwhile.
    pub(crate) fn forget_place(&self, at: &At) {
        self.lists.lock().remove(at);
        let set = self.set();
        if !set.plugins.iter().any(|p| p.config.off.contains(at)) {
            return;
        }
        // It is still the same set for every copy that runs.
        let without = |p: &Arc<Plugin>| {
            let off = p.config.off.iter().filter(|o| *o != at).cloned().collect();
            Arc::new(Plugin { config: PluginConfig { off, ..p.config.clone() }, ..Plugin::clone(p) })
        };
        self.put(Set { number: set.number, plugins: set.plugins.iter().map(without).collect(), logins: set.logins.clone() });
    }

    /// Plugins somebody switched off, and where.
    pub fn switched_off(&self) -> Vec<(At, String)> {
        self.lists.lock().iter().flat_map(|(at, l)| l.off.iter().map(|n| (at.clone(), n.clone()))).collect()
    }
}

impl Layout {
    /// Load the plugins of the configuration for the first time, and make sure that all of them work.
    pub fn start_plugins(self: &Arc<Self>, configs: Vec<PluginConfig>, lists: AllLists) -> Result<(), String> {
        let set = self.plugins.prepare(configs)?;
        self.permissions.declare(self.check_plugins(&set, &self.map())?);
        self.plugins.know(lists);
        self.plugins.put(set);
        Ok(())
    }

    /// The configuration as it is now or would be with these files, and the Instances it is for.
    fn configured_plugins(&self, files: &Edited) -> Result<(Configured, Map), Message> {
        let mut found = self.source.as_ref().ok_or("There is no configuration to load plugins from")?(files)?;
        let map = self.map();
        let structure = Arc::new(std::mem::take(&mut found.structure));
        if found.network != self.network || Map::of(structure).places != map.places {
            return Err(say!("There are other Services or Instances in the files now. Use `/network reload`, which loads the plugins as well"));
        }
        Ok((found, map))
    }

    /// Load everything anew. If anything is wrong, the plugins that run stay.
    pub fn reload_plugins(self: &Arc<Self>) -> Result<Message, Message> {
        let _one = self.plugins.loading.lock();
        let (found, map) = self.configured_plugins(&Edited::new())?;
        let set = self.plugins.prepare(found.plugins)?;
        self.permissions.declare(self.check_plugins(&set, &map)?);
        let names: Vec<&str> = set.plugins.iter().map(|p| p.config.name.as_str()).collect();
        let said = match names.is_empty() {
            true => "No plugins are configured".into(),
            false => say!("Loaded {}", joined(names.into_iter().map(Name), ", ")),
        };
        self.plugins.know(found.lists);
        self.plugins.put(set);
        tracing::info!("{said}");
        Ok(said)
    }

    /// A single server is one Instance, whatever somebody calls it.
    fn plugins_at(&self, at: At) -> At {
        match self.permissions.places().next() {
            Some(only) if !self.network => At::Instance(only.id.clone()),
            _ => at,
        }
    }

    /// Whether a player may change plugins of this whole place, with every Instance in it.
    pub(crate) fn may_change_plugins(&self, player: Uuid, at: &At) -> bool {
        let at = self.plugins_at(at.clone());
        let has = |place: Option<&Place>| self.permissions.has(player, PLUGINS, place);
        let whole = match &at {
            At::Network => has(None),
            // Also if it has no Instance at the moment.
            At::Service(name) => has(Some(&Place { id: String::new(), service: name.clone(), instance: String::new() })),
            At::Instance(_) => true,
        };
        whole && self.permissions.places().filter(|p| at.covers(Some(p))).all(|p| has(Some(&p)))
    }

    /// The file that has the plugins of a place.
    fn plugin_file(&self, at: &At) -> Result<PathBuf, String> {
        Ok(match at {
            At::Network => self.root.join("network.toml"),
            At::Service(name) => self.root.join("services").join(name).join("service.toml"),
            At::Instance(id) => self.instance(id).ok_or("The Instance is gone")?.config.clone(),
        })
    }

    /// Names of the files that could be loaded in an Instance and do not run there.
    pub(crate) fn loadable_plugins(&self, place: &Place) -> Vec<String> {
        let mut folders = vec![self.root.join("plugins")];
        if self.network {
            folders.push(self.root.join("services").join(&place.service).join("plugins"));
            folders.extend(self.instance(&place.id).and_then(|i| Some(i.config.parent()?.join("plugins"))));
        }
        let files = folders.iter().filter_map(|f| std::fs::read_dir(f).ok()).flatten().flatten().map(|f| f.path());
        let names = files.filter(|f| f.extension().is_some_and(|e| e == "wasm"));
        let mut names: Vec<String> = names.filter_map(|f| f.file_stem()?.to_str().map(Into::into)).collect();
        let running = self.plugins.running(place);
        names.retain(|n| !running.contains(n));
        names.sort();
        names.dedup();
        names
    }

    /// What has to be different in the files so that a plugin runs in this place.
    fn edits_to_load(&self, name: &str, at: &At, lists: &AllLists) -> Result<Vec<Edit>, Message> {
        let has = |list: &[String]| list.iter().any(|n| n == name);
        let (above, inside): (Vec<_>, Vec<_>) = (
            lists.iter().filter(|(a, _)| *a != at && self.permissions.within(a, at)).collect(),
            lists.iter().filter(|(a, _)| self.permissions.within(at, a)).collect(),
        );
        if let Some((wide, _)) = above.iter().find(|(_, l)| has(&l.off)) {
            return Err(say!(
                "{} is switched off for {}. `/plugins load {} {}` switches it on there",
                Name(name),
                self.permissions.placed(wide),
                name,
                self.permissions.flag(wide)
            ));
        }
        let off = inside.iter().filter(|(_, l)| has(&l.off));
        let mut edits: Vec<Edit> = off.map(|(a, _)| Edit { at: (*a).clone(), list: OFF, add: false }).collect();
        if above.iter().any(|(_, l)| has(&l.on)) || lists.get(at).is_some_and(|l| has(&l.on)) {
            return Ok(edits);
        }
        let parts: Vec<Message> = inside.iter().filter(|(_, l)| has(&l.on)).map(|(a, _)| self.permissions.placed(a)).collect();
        if parts.is_empty() {
            if matches!(at, At::Instance(id) if self.instance(id).is_some_and(|i| i.made.is_some())) {
                return Err(say!(
                    "{} was made from a Template, so it has the plugins of its Service and none of its own. Load {} there",
                    self.permissions.placed(at),
                    Name(name)
                ));
            }
            edits.push(Edit { at: at.clone(), list: ON, add: true });
        } else if edits.is_empty() {
            return Err(say!(
                "{} is installed for {}, so it cannot be for {} as well. Take it out of the list {} there first",
                Name(name),
                joined(parts, " and "),
                self.permissions.placed(at),
                Name(ON)
            ));
        }
        Ok(edits)
    }

    /// Write the changes into the files as they are at this moment, all of them or none.
    fn keep_plugin_edits(&self, name: &str, edits: &[Edit]) -> Result<(), String> {
        // Commands such as /difficulty write into the file of an Instance, too. They wait until this is over.
        // Two edits can be for the same file, whose lock must be taken only once.
        let ids: BTreeSet<_> = edits.iter().filter_map(|e| if let At::Instance(id) = &e.at { Some(id) } else { None }).collect();
        let instances: Vec<_> = ids.into_iter().filter_map(|id| self.instance(id)).collect();
        let _alone: Vec<_> = instances.iter().map(|i| i.commanded.lock()).collect();
        let write = |path: &Path, text: &str| crate::disk::replace(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()));
        let mut before: Vec<(PathBuf, String)> = Vec::new();
        let mut one = |edit: &Edit| {
            let path = self.plugin_file(&edit.at)?;
            let bad = |e: String| format!("{}: {e}", path.display());
            let source = std::fs::read_to_string(&path).map_err(|e| bad(e.to_string()))?;
            let text = edited(&source, name, edit.list, edit.add).map_err(bad)?;
            write(&path, &text)?;
            before.push((path, source));
            Ok(())
        };
        let done: Result<(), String> = edits.iter().try_for_each(&mut one);
        let Err(mut why) = done else { return Ok(()) };
        for (path, source) in before.iter().rev() {
            if let Err(e) = write(path, source) {
                why.push_str(&format!(". The change is in this file already and could not be taken back: {e}"));
            }
        }
        Err(why)
    }

    /// Load, unload or reload one plugin. `at` is where; all others go on, and so does this one elsewhere. A reload
    /// concerns all Instances the plugin is installed for, because they have the same file and settings. `may` says
    /// whether whoever asks may change a place. If anything is wrong, nothing changes.
    pub fn change_plugin(self: &Arc<Self>, name: &str, change: Change, at: At, may: &dyn Fn(&At) -> bool) -> Result<Message, Message> {
        let _one = self.plugins.loading.lock();
        let at = self.plugins_at(at);
        let shown = |at: &At| self.permissions.placed(at);
        let allowed = |at: &At| {
            if may(at) { Ok(()) } else { Err(say!("You need the permission {} for {}", Name(PLUGINS), shown(at))) }
        };
        let running = self.plugins.set();
        let map = self.map();
        // A Service can be without Instances until a plugin makes some. What is installed for it still routes players.
        let vacant = |at: &At| !map.places.iter().any(|p| at.covers(Some(p)));
        let waits = |c: &PluginConfig| {
            let (own, within) = (c.at(), |a: &At, b: &At| self.permissions.within(a, b));
            vacant(&own) && within(&at, &own) || vacant(&at) && within(&own, &at) && !c.off.iter().any(|o| within(o, &at))
        };
        let here = |c: &PluginConfig| {
            c.name == name && (waits(c) || map.places.iter().any(|p| at.covers(Some(p)) && c.reaches(p)))
        };
        if change != Change::Load && !running.plugins.iter().any(|p| here(&p.config)) {
            return Err(say!("{} does not run in {}", Name(name), shown(&at)));
        }
        if change == Change::Reload {
            return self.reload_plugin(name, &running, &|c| here(c), &allowed);
        }
        allowed(&at)?;
        let load = change == Change::Load;
        let edits = if load {
            self.edits_to_load(name, &at, &self.configured_plugins(&Edited::new())?.0.lists)?
        } else {
            // Without a look at the files first: that of the plugin may be gone, which this puts right.
            vec![Edit { at: at.clone(), list: OFF, add: true }]
        };
        let mut files = Edited::new();
        for edit in &edits {
            let path = self.plugin_file(&edit.at)?;
            let bad = |e: String| format!("{}: {e}", path.display());
            let source = match files.remove(&path) {
                Some(text) => text,
                None => std::fs::read_to_string(&path).map_err(|e| bad(e.to_string()))?,
            };
            let text = edited(&source, name, edit.list, edit.add).map_err(bad)?;
            files.insert(path, text);
        }
        let (found, _) = self.configured_plugins(&files)?;

        // What runs nowhere any more is read again, because its file may be another one by now.
        let idle = |c: &PluginConfig| !vacant(&c.at()) && !map.places.iter().any(|p| c.reaches(p));
        let mut plugins = Vec::with_capacity(running.plugins.len() + 1);
        for plugin in &running.plugins {
            if plugin.config.name != name {
                plugins.push(plugin.clone());
                continue;
            }
            let mut off = plugin.config.off.clone();
            if load {
                if idle(&plugin.config) {
                    continue;
                }
                // The files may say more by now, but that is for a reload.
                // One that is in no list any more does not come back: what the files have now is loaded instead.
                if found.plugins.iter().any(|c| c.same_place(&plugin.config)) {
                    off.retain(|o| !self.permissions.within(&at, o));
                }
            } else if self.permissions.within(&at, &plugin.config.at()) {
                continue;
            } else {
                off.push(at.clone());
                off.sort();
                off.dedup();
            }
            // Only the places are different, so the copies that stay need not start anew.
            let config = PluginConfig { off, ..plugin.config.clone() };
            plugins.push(Arc::new(Plugin { config, ..Plugin::clone(plugin) }));
        }
        if load {
            let runs = |c: &PluginConfig| running.plugins.iter().any(|p| p.config.same_place(c) && !idle(&p.config));
            let new: Vec<PluginConfig> = found.plugins.iter().filter(|c| here(c) && !runs(c)).cloned().collect();
            let outside = |c: &PluginConfig| map.places.iter().any(|p| !at.covers(Some(p)) && c.reaches(p));
            if let Some(wide) = new.iter().find(|c| outside(c)) {
                let place = shown(&wide.at());
                return Err(say!(
                    "The files have other changes: {} is installed for {}, so this would start it outside of {} as well. \
                     Use `/plugins reload`, or name the wider place",
                    Name(name),
                    place,
                    shown(&at)
                ));
            }
            if new.is_empty() && edits.is_empty() {
                return Err(say!("{} is loaded already. `/plugins reload {}` loads it anew", Name(name), name));
            }
            self.add_plugins(&mut plugins, new, &found.plugins)?;
        }
        // Where it runs now, which can be less than what was asked for.
        let mut places: Vec<Message> = Vec::new();
        for config in plugins.iter().map(|p| &p.config).filter(|c| here(c)) {
            let own = config.at();
            places.push(shown(if self.permissions.within(&at, &own) { &own } else { &at }));
        }
        if load && places.is_empty() {
            return Err(say!("{} is still switched off there since the files were read last. Use `/plugins reload`", Name(name)));
        }
        let set = Set { number: running.number + 1, plugins, logins: OnceLock::new() };
        let permissions = self.check_plugins(&set, &map)?;
        self.keep_plugin_edits(name, &edits)?;
        self.permissions.declare(permissions);
        self.plugins.know(found.lists);
        self.plugins.put(set);
        let said = match load {
            true => say!("Loaded {} for {}", Name(name), joined(places, " and ")),
            false => say!("Unloaded {} from {}", Name(name), shown(&at)),
        };
        tracing::info!("{said}");
        Ok(said)
    }

    fn reload_plugin(
        self: &Arc<Self>, name: &str, running: &Set, here: &dyn Fn(&PluginConfig) -> bool, allowed: &dyn Fn(&At) -> Result<(), Message>,
    ) -> Result<Message, Message> {
        let (found, map) = self.configured_plugins(&Edited::new())?;
        let (old, mut plugins): (Vec<_>, Vec<_>) = running.plugins.iter().cloned().partition(|p| here(&p.config));
        for plugin in &old {
            allowed(&plugin.config.at())?;
        }
        let new: Vec<PluginConfig> = found.plugins.iter().filter(|c| old.iter().any(|p| p.config.same_place(c))).cloned().collect();
        if new.len() < old.len() {
            return Err(say!("{} is not in the list of plugins in the configuration any more. `/plugins unload {}` stops it", Name(name), name));
        }
        let places: Vec<Message> = new.iter().map(|c| self.permissions.placed(&c.at())).collect();
        self.add_plugins(&mut plugins, new, &found.plugins)?;
        let set = Set { number: running.number + 1, plugins, logins: OnceLock::new() };
        self.permissions.declare(self.check_plugins(&set, &map)?);
        self.plugins.know(found.lists);
        self.plugins.put(set);
        let said = say!("Reloaded {} for {}", Name(name), joined(places, " and "));
        tracing::info!("{said}");
        Ok(said)
    }

    /// Load plugins, and put them where the configuration has them, because they are asked in that order.
    fn add_plugins(&self, plugins: &mut Vec<Arc<Plugin>>, new: Vec<PluginConfig>, order: &[PluginConfig]) -> Result<(), String> {
        for plugin in self.plugins.prepare(new)?.plugins {
            let before: Vec<&PluginConfig> = order.iter().take_while(|c| !c.same_place(&plugin.config)).collect();
            let last = plugins.iter().rposition(|p| before.iter().any(|c| c.same_place(&p.config)));
            plugins.insert(last.map_or(0, |i| i + 1), plugin);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_keeps_everything_else() {
        let file = "# Mine\r\nplugins = [\"shop\"] # and this\r\n\r\n# Play\r\n[gameplay]\r\npvp = false\r\n";
        let off = edited(file, "shop", OFF, true).unwrap();
        assert_eq!(off, file.replace("# and this\r\n", "# and this\r\nplugins_off = [\"shop\"]\r\n"));
        assert_eq!(edited(&off, "shop", OFF, true).unwrap(), off);
        assert_eq!(edited(&off, "shop", OFF, false).unwrap(), file);
        assert_eq!(edited(file, "economy", ON, true).unwrap(), file.replace("[\"shop\"]", "[\"shop\", \"economy\"]"));
        assert_eq!(edited("[gameplay]\npvp = false\n", "shop", ON, true).unwrap(), "plugins = [\"shop\"]\n[gameplay]\npvp = false\n");
        let long = edited("plugins = [\n    \"a\",\n    \"b\",\n]\n", "c", ON, true).unwrap();
        let read: toml_edit::DocumentMut = long.parse().unwrap();
        assert_eq!(read["plugins"].as_array().unwrap().len(), 3);
        assert!(edited("plugins = 3\n", "shop", ON, true).is_err());
    }
}
