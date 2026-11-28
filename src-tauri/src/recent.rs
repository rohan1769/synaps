//! Recently opened vaults (device-local, in the app-data dir; never synced).

use std::time::{SystemTime, UNIX_EPOCH};

use crate::dto::RecentVault;

const MAX: usize = 10;

fn file() -> Option<std::path::PathBuf> {
    synapse_index::app_data_root().ok().map(|d| d.join("recent-vaults.json"))
}

pub fn list() -> Vec<RecentVault> {
    file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice::<Vec<RecentVault>>(&b).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|v| std::path::Path::new(&v.root).is_dir())
        .collect()
}

pub fn remember(name: &str, root: &str) {
    let Some(f) = file() else { return };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0);
    let mut all = list();
    all.retain(|v| v.root != root);
    all.insert(0, RecentVault { name: name.to_owned(), root: root.to_owned(), opened_at: now });
    all.truncate(MAX);
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_vec_pretty(&all) {
        let _ = std::fs::write(f, json);
    }
}
