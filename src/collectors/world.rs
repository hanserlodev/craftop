//! Slow world collector: computes world directory size, `.mca` region file count, and latest backup.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, Default)]
pub struct WorldStats {
    pub size_bytes: Option<u64>,
    pub region_files: Option<usize>,
    pub last_backup: Option<String>,
}

/// Scan a Minecraft server directory for world size, `.mca` region count, and sibling `backups/`.
pub fn scan_server_world(server_dir: &Path) -> WorldStats {
    let world_dirs = ["world", "world_nether", "world_the_end"];
    let mut total_bytes: u64 = 0;
    let mut mca_count: usize = 0;
    let mut found_any = false;

    for sub in world_dirs {
        let path = server_dir.join(sub);
        if path.is_dir() {
            found_any = true;
            let (bytes, mca) = walk_dir(&path);
            total_bytes = total_bytes.saturating_add(bytes);
            mca_count = mca_count.saturating_add(mca);
        }
    }

    let last_backup = find_latest_backup(server_dir);

    WorldStats {
        size_bytes: found_any.then_some(total_bytes),
        region_files: found_any.then_some(mca_count),
        last_backup,
    }
}

fn walk_dir(root: &Path) -> (u64, usize) {
    let mut bytes = 0u64;
    let mut mca = 0usize;
    let mut stack: Vec<PathBuf> = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(meta) = entry.metadata() {
                bytes = bytes.saturating_add(meta.len());
                if path.extension().and_then(|e| e.to_str()) == Some("mca") {
                    mca += 1;
                }
            }
        }
    }

    (bytes, mca)
}

fn find_latest_backup(server_dir: &Path) -> Option<String> {
    let mut candidates = vec![server_dir.join("backups")];
    if let Some(parent) = server_dir.parent() {
        candidates.push(parent.join("backups"));
    }

    let mut newest: Option<(SystemTime, String)> = None;
    for dir in candidates {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let Ok(modified) = meta.modified() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().to_string();
            if newest.as_ref().is_none_or(|(t, _)| modified > *t) {
                newest = Some((modified, name));
            }
        }
    }

    newest.map(|(_, name)| name)
}
