//! Snapshots as the board, the CLI and the MCP server all use them: one place that owns snapshots.json, keeps the
//! automatic snapshot up to date and runs one restore at a time. No Tauri here, so it's tested without the app.

use crate::live;
use crate::platform::Platform;
use crate::snapshots::{self, Progress, Saved, Store};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How often the automatic snapshot is brought up to date.
const KEEP_EVERY: Duration = Duration::from_secs(60);

/// A snapshot in a list.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub id: u64,
    pub name: Option<String>,
    pub automatic: bool,
    /// The automatic one for this sign-in, still being brought up to date.
    pub current: bool,
    pub taken: u64,
    pub windows: usize,
    /// Each app once, front-most first.
    pub apps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub supported: bool,
    /// Newest first.
    pub snapshots: Vec<Summary>,
    /// The desk from before the last restart, if the user hasn't restored or dismissed it.
    pub offer: Option<u64>,
    /// The restore running now, or the last one's result.
    pub restore: Option<Progress>,
}

pub struct Service {
    platform: Arc<dyn Platform>,
    path: PathBuf,
    /// Err when snapshots.json couldn't be read: nothing is saved then, so the file isn't written over.
    store: Mutex<Result<Store, String>>,
    restore: Mutex<Option<Progress>>,
    changed: Box<dyn Fn() + Send + Sync>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Service {
    pub fn new(platform: Arc<dyn Platform>, path: PathBuf, changed: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let store = Store::load(&path);
        Arc::new(Self {
            platform,
            path,
            store: Mutex::new(store),
            restore: Mutex::new(None),
            changed: Box::new(changed),
        })
    }

    fn supported(&self) -> Result<(), String> {
        if self.platform.can_restore() {
            Ok(())
        } else if !self.platform.permission().usable() {
            Err("MingDesk needs the Accessibility permission first. Open MingDesk to allow it.".into())
        } else {
            Err("Snapshots don't work on this system yet.".into())
        }
    }

    /// Changes the store and saves it; if saving fails, nothing changes.
    fn edit<T>(&self, f: impl FnOnce(&mut Store) -> Result<T, String>) -> Result<T, String> {
        let out = {
            let mut held = self.store.lock().map_err(|e| e.to_string())?;
            let mut next = held.clone()?;
            let out = f(&mut next)?;
            live::save(&self.path, &next)?;
            *held = Ok(next);
            out
        };
        (self.changed)();
        Ok(out)
    }

    pub fn view(&self) -> Result<View, String> {
        let supported = self.platform.can_restore();
        let store = self.store.lock().map_err(|e| e.to_string())?.clone()?;
        let session = self.platform.session();
        let mut list: Vec<Summary> = store.snapshots.iter().map(|s| summary(s, session.as_deref())).collect();
        list.sort_by_key(|s| std::cmp::Reverse((s.taken, s.id)));
        Ok(View {
            supported,
            snapshots: list,
            offer: store.offer(session.as_deref()).filter(|s| supported && !s.windows.is_empty()).map(|s| s.id),
            restore: self.restore.lock().map_err(|e| e.to_string())?.clone(),
        })
    }

    pub fn get(&self, id: u64) -> Result<Saved, String> {
        self.store
            .lock()
            .map_err(|e| e.to_string())?
            .clone()?
            .get(id)
            .cloned()
            .ok_or_else(|| format!("There's no snapshot {id}."))
    }

    /// Saves the desk. Returns the snapshot's id and whether it updated one with that name.
    pub fn take(&self, name: Option<String>) -> Result<(u64, bool), String> {
        self.supported()?;
        let s = snapshots::capture(self.platform.as_ref(), now())?;
        if s.windows.is_empty() {
            return Err("No windows are open to save.".into());
        }
        self.edit(|store| Ok(store.add(s, name)))
    }

    pub fn delete(&self, id: u64) -> Result<(), String> {
        self.edit(|store| if store.delete(id) { Ok(()) } else { Err(format!("There's no snapshot {id}.")) })
    }

    /// "Not now" on the offer after a restart. The snapshot stays in the list.
    pub fn dismiss(&self, id: u64) -> Result<(), String> {
        self.edit(|store| {
            store.answered = store.answered.max(Some(id));
            Ok(())
        })
    }

    /// Starts putting a snapshot back, in the background; `view().restore` follows it.
    pub fn restore(self: &Arc<Self>, id: u64, close_unused: bool) -> Result<(), String> {
        self.supported()?;
        let saved = self.get(id)?;
        {
            let mut running = self.restore.lock().map_err(|e| e.to_string())?;
            if running.as_ref().is_some_and(|p| !p.done) {
                return Err("A snapshot is being restored already.".into());
            }
            *running = Some(Progress { snapshot: id, total: saved.windows.len(), ..Default::default() });
        }
        if saved.automatic && let Err(e) = self.dismiss(id) {
            eprintln!("MingDesk: {e}"); // it would only be offered again
        }
        (self.changed)();
        let me = self.clone();
        std::thread::spawn(move || {
            let set = |p: Progress| {
                *me.restore.lock().unwrap() = Some(p);
                (me.changed)();
            };
            let out = snapshots::restore(me.platform.as_ref(), &saved, close_unused, |p| set(p.clone()), std::thread::sleep);
            if let Err(e) = out {
                set(Progress {
                    snapshot: id,
                    total: saved.windows.len(),
                    done: true,
                    missing: vec![snapshots::Missing { app: "MingDesk".into(), title: String::new(), why: e }],
                    ..Default::default()
                });
            }
        });
        Ok(())
    }

    /// Brings the automatic snapshot up to date, unless apps are closing for a shutdown or a restore is moving
    /// things.
    pub fn keep(&self) -> Result<(), String> {
        let busy = self.restore.lock().map_err(|e| e.to_string())?.as_ref().is_some_and(|p| !p.done);
        if busy || !self.platform.can_restore() || self.platform.ending() {
            return Ok(());
        }
        let s = snapshots::capture(self.platform.as_ref(), now())?;
        // Without a sign-in id there's no telling this desk from the one before a restart. And a shutdown may have
        // begun during the capture.
        if s.windows.is_empty() || s.session.is_none() || self.platform.ending() {
            return Ok(());
        }
        self.edit(|store| {
            store.keep(s);
            Ok(())
        })
    }

    pub fn start_keeping(self: &Arc<Self>) {
        let me = self.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(KEEP_EVERY);
                if let Err(e) = me.keep() {
                    eprintln!("MingDesk: automatic snapshot: {e}");
                }
            }
        });
    }
}

fn summary(s: &Saved, session: Option<&str>) -> Summary {
    let mut apps: Vec<String> = Vec::new();
    for w in &s.windows {
        if !apps.contains(&w.app) {
            apps.push(w.app.clone());
        }
    }
    Summary {
        id: s.id,
        name: s.name.clone(),
        automatic: s.automatic,
        current: s.automatic && s.session.as_deref() == session,
        taken: s.taken,
        windows: s.windows.len(),
        apps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Rect;
    use crate::platform::fake::{FakePlatform, display, window};

    fn setup(tag: &str) -> (Arc<FakePlatform>, PathBuf) {
        let r = Rect::new(0.0, 0.0, 800.0, 600.0);
        let p = Arc::new(FakePlatform::with(vec![display("one", r, true)], vec![window(1, "Notes", "n", r, 0)]));
        let dir = std::env::temp_dir().join(format!("mingdesk-svc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (p, dir.join("snapshots.json"))
    }

    #[test]
    fn a_shutdown_in_progress_never_updates_the_automatic_snapshot() {
        let (p, path) = setup("ending");
        let s = Service::new(p.clone(), path.clone(), || {});
        s.keep().unwrap();
        *p.ending.lock().unwrap() = true;
        p.snapshot.lock().unwrap().windows.push(window(2, "Late", "l", Rect::new(0.0, 0.0, 9.0, 9.0), 1));
        s.keep().unwrap();
        assert_eq!(s.view().unwrap().snapshots[0].windows, 1);

        // MingDesk starts again after the restart and offers it.
        *p.ending.lock().unwrap() = false;
        *p.session.lock().unwrap() = "second".into();
        let s = Service::new(p, path.clone(), || {});
        let offer = s.view().unwrap().offer.unwrap();
        s.dismiss(offer).unwrap();
        let v = s.view().unwrap();
        assert_eq!((v.offer, v.snapshots.len()), (None, 1));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn an_unreadable_file_is_never_written_over() {
        let (p, path) = setup("broken");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not json").unwrap();
        let s = Service::new(p, path.clone(), || {});
        assert!(s.view().is_err() && s.take(None).is_err() && s.keep().is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "not json");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
