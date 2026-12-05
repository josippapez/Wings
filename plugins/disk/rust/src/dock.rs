//! What the plugin line in the sidebar shows: the free space of the startup disk, from the disks the plugin has just
//! read for a scan or a tool. Nothing reads the disks only for this, and there is no low-space level to warn at.

use crate::{bytes::bytes, df::DiskRow};
use serde_json::{Value, json};

/// The startup disk's free space, or the first disk's. None, which clears it, when there is no disk.
pub fn dock_status(rows: &[DiskRow]) -> Value {
    let Some(row) = rows.iter().find(|row| row.disk.mount == "/").or(rows.first()) else {
        return Value::Null;
    };
    let free = bytes(row.disk.free);
    json!({
        "value": format!("{free} free"),
        "detail": format!("{free} free on {}", row.disk.name),
        "actions": [{ "id": "open", "label": "Open", "primary": true }],
    })
}

/// What a click on the plugin line's card asks for: the Disk usage view.
pub fn dock_view(action: &Value) -> Option<&'static str> {
    (action["source"] == "dock" && action["actionId"] == "open").then_some("map")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::df::Disk;

    fn row(name: &str, mount: &str, free: u64) -> DiskRow {
        DiskRow { disk: Disk { name: name.into(), mount: mount.into(), fs: "apfs".into(), kind: "ssd".into(), removable: false, total: 500_000_000_000, free }, used: 0, purgeable: 0, others: Vec::new() }
    }

    #[test]
    fn no_disk_clears_it() {
        assert_eq!(dock_status(&[]), Value::Null);
    }

    #[test]
    fn it_shows_the_startup_disks_free_space_quietly() {
        let status = dock_status(&[row("Backup", "/Volumes/Backup", 5_000_000_000), row("Macintosh HD", "/", 212_000_000_000)]);
        assert_eq!(status["value"], "212 GB free");
        assert_eq!(status["detail"], "212 GB free on Macintosh HD");
        assert!(status.get("tone").is_none());
        assert_eq!(status["actions"], json!([{ "id": "open", "label": "Open", "primary": true }]));
    }

    #[test]
    fn a_dock_click_on_open_opens_the_map_view_and_nothing_else_does() {
        assert_eq!(dock_view(&json!({ "source": "dock", "projectId": null, "actionId": "open" })), Some("map"));
        assert_eq!(dock_view(&json!({ "source": "dock", "actionId": "x" })), None);
    }
}
