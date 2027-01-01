//! Writes the survival state of worlds away from the tick.
//!
//! A world hands over a snapshot while it is locked, so snapshots arrive in the order they were
//! taken. Only the newest one of a world waits; whoever needs the file calls [`Saver::settle`].

use crate::reload::Away;
use crate::survival_persist::SurvivalSnapshot;
use parking_lot::{Condvar, Mutex};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

pub struct SaveJob {
    pub data_dir: PathBuf,
    pub host: String,
    pub snapshot: SurvivalSnapshot,
    /// Where to save when the folder was moved. Only Instances of a Network have that.
    pub(crate) away: Option<Away>,
}

impl SaveJob {
    fn write(self, known: &Mutex<FxHashMap<PathBuf, u64>>, failed: &Mutex<FxHashSet<PathBuf>>) {
        let host = self.host.clone();
        let all: Vec<PathBuf> = self.snapshot.more_worlds.iter().map(|w| w.folder.clone()).collect();
        let write = AssertUnwindSafe(|| {
            // Only one thread writes for an Instance, so what it knows of its folders can go with it.
            let folders: Vec<PathBuf> = self.snapshot.more_worlds.iter().map(|w| w.folder.clone()).collect();
            let mut own: FxHashMap<PathBuf, u64> = {
                let mut all = known.lock();
                folders.into_iter().filter_map(|f| all.remove_entry(&f)).collect()
            };
            let done = self.snapshot.write(&self.data_dir, &self.host, &mut own, self.away.as_ref());
            known.lock().extend(own);
            done
        });
        let result = catch_unwind(write);
        if !matches!(result, Ok(Ok(()))) {
            failed.lock().extend(all);
        }
        match result {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::error!("Could not save {host}: {error}"),
            Err(_) => tracing::error!("Could not save {host}: the snapshot is broken"),
        }
    }
}

#[derive(Default)]
struct Queue {
    waiting: FxHashMap<u64, SaveJob>,
    /// May name worlds that no longer wait.
    order: VecDeque<u64>,
    writing: FxHashSet<u64>,
    closed: bool,
}

#[derive(Default)]
pub struct Saver {
    queue: Mutex<Queue>,
    changed: Condvar,
    /// What the files of Worlds have in them, so that those nobody was in are not written again.
    known: Mutex<FxHashMap<PathBuf, u64>>,
    /// Worlds that did not get into their files.
    failed: Mutex<FxHashSet<PathBuf>>,
}

impl Saver {
    pub fn submit(&self, tenant: u64, job: SaveJob) {
        let mut job = job;
        let mut q = self.queue.lock();
        if let Some(old) = q.waiting.get_mut(&tenant) {
            // Changed blocks are only handed over once.
            for mut w in std::mem::take(&mut old.snapshot.more_worlds) {
                match job.snapshot.more_worlds.iter_mut().find(|n| n.folder == w.folder) {
                    Some(new) => new.blocks = new.blocks.take().or(w.blocks.take()),
                    // So are Worlds in which nothing changes any more.
                    None => job.snapshot.carry(w, &mut old.snapshot),
                }
            }
        }
        let replaced = q.waiting.insert(tenant, job);
        if replaced.is_none() {
            q.order.push_back(tenant);
        }
        drop(q);
        self.changed.notify_all();
        // Freeing a big snapshot takes a while as well.
        drop(replaced);
    }

    /// Returns once everything submitted for this world is in its file.
    pub fn settle(&self, tenant: u64) {
        let mut q = self.queue.lock();
        while q.writing.contains(&tenant) {
            self.changed.wait(&mut q);
        }
        let Some(job) = q.waiting.remove(&tenant) else { return };
        q.writing.insert(tenant);
        drop(q);
        job.write(&self.known, &self.failed);
        self.queue.lock().writing.remove(&tenant);
        self.changed.notify_all();
    }

    /// Whether a World has to be handed over again, with all of its changed blocks.
    pub fn take_failed(&self, folder: &std::path::Path) -> bool {
        self.failed.lock().remove(folder)
    }

    /// The files of this folder are from somewhere else now.
    pub fn forget(&self, folder: &std::path::Path) {
        self.known.lock().remove(folder);
    }

    /// Returns once everything submitted so far is in its file.
    pub fn settle_all(&self) {
        let tenants: Vec<u64> = {
            let q = self.queue.lock();
            q.waiting.keys().chain(&q.writing).copied().collect()
        };
        tenants.into_iter().for_each(|t| self.settle(t));
    }

    fn run(&self) {
        loop {
            let mut q = self.queue.lock();
            let next = loop {
                match q.order.pop_front() {
                    Some(tenant) => break tenant,
                    None if q.closed => return,
                    None => self.changed.wait(&mut q),
                }
            };
            drop(q);
            self.settle(next);
        }
    }
}

/// The thread behind a [`Saver`]. Dropping it writes what still waits.
pub struct SaveThread(Arc<Saver>, Option<JoinHandle<()>>);

impl SaveThread {
    pub fn start() -> std::io::Result<Self> {
        let saver = Arc::new(Saver::default());
        let worker = Arc::clone(&saver);
        let thread = std::thread::Builder::new().name("atomic-save".into()).spawn(move || worker.run())?;
        Ok(Self(saver, Some(thread)))
    }
}

impl std::ops::Deref for SaveThread {
    type Target = Arc<Saver>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for SaveThread {
    fn drop(&mut self) {
        self.0.queue.lock().closed = true;
        self.0.changed.notify_all();
        let _ = self.1.take().map(JoinHandle::join);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::survival_persist::load_survival_state;

    #[test]
    fn changed_blocks_of_a_world_are_not_lost_on_the_way() {
        use crate::worlds::save::{WorldSave, WorldSnapshot, read};
        use atomic_protocol::types::BlockPos;
        use atomic_world::World;
        let dir = std::env::temp_dir().join(format!("atomic-saver-{}", uuid::Uuid::new_v4()));
        let folder = dir.join("farms");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("world.toml"), "type = \"flat\"").unwrap();
        let saver = Saver::default();
        let submit = |blocks: Option<u16>, day_time: i64| {
            let blocks = blocks.map(|st| {
                let mut all = crate::worlds::save::Blocks::default();
                all[0].blocks.push((BlockPos::new(1, 2, 3), st));
                all
            });
            let rest = WorldSave { day_time, ..WorldSave::default() };
            let world = WorldSnapshot { world: World::named("farms"), folder: folder.clone(), entities: Vec::new(), blocks, rest };
            let snapshot = SurvivalSnapshot { more_worlds: vec![world], ..SurvivalSnapshot::default() };
            saver.submit(1, SaveJob { data_dir: dir.clone(), host: "w".into(), snapshot, away: None });
        };
        // The second one replaces the first before it was written, and has no new blocks.
        submit(Some(7), 1);
        submit(None, 2);
        saver.settle(1);
        let (save, blocks) = read(&folder).unwrap();
        assert_eq!((save.unwrap().day_time, blocks[0].blocks.as_slice()), (2, &[(BlockPos::new(1, 2, 3), 7)][..]));
        assert!(!saver.take_failed(&folder));
        // The second one leaves the World out, as nothing changed there since the first.
        submit(None, 4);
        saver.submit(1, SaveJob { data_dir: dir.clone(), host: "w".into(), snapshot: SurvivalSnapshot::default(), away: None });
        saver.settle(1);
        assert_eq!(read(&folder).unwrap().0.unwrap().day_time, 4);
        // Something is in the way of the file.
        std::fs::remove_file(folder.join("blocks.dat")).unwrap();
        std::fs::create_dir(folder.join("blocks.dat")).unwrap();
        submit(Some(8), 3);
        saver.settle(1);
        assert!(saver.take_failed(&folder) && !saver.take_failed(&folder));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_newest_snapshot_is_the_one_in_the_file() {
        let dir = std::env::temp_dir().join(format!("atomic-saver-{}", uuid::Uuid::new_v4()));
        let thread = SaveThread::start().unwrap();
        for round in 0..200 {
            for tenant in 0..4u64 {
                let mut snapshot = SurvivalSnapshot::default();
                snapshot.rest.end_deltas = vec![(round, tenant as i32, 0, 1)];
                thread.submit(tenant, SaveJob { data_dir: dir.clone(), host: format!("w{tenant}"), snapshot, away: None });
            }
            let tenant = round as u64 % 4;
            thread.settle(tenant);
            assert_eq!(load_survival_state(&dir, &format!("w{tenant}")).unwrap().end_deltas[0].0, round);
        }
        drop(thread);
        for tenant in 0..4 {
            assert_eq!(load_survival_state(&dir, &format!("w{tenant}")).unwrap().end_deltas[0].0, 199);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
