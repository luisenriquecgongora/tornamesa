//! Which drives a Pioneer player can read with no laptop.
//!
//! Pure logic lives here so it can be tested; `main.rs` only feeds it sysinfo's disk list.
//! Sources: Pioneer's XDJ-XZ specifications and the rekordbox USB export guide (see docs/RESEARCH.md).

use serde::Serialize;

/// How well Pioneer players can read a file system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PlayerSupport {
    /// FAT32: every Pioneer player since the CDJ-900 reads it (files up to 4 GB).
    All,
    /// exFAT: only newer players (CDJ-3000, CDJ-3000X, XDJ-XZ, XDJ-RX3, XDJ-AZ, OPUS-QUAD, OMNIS-DUO).
    NewerOnly,
    /// HFS+ (Mac): most players read it, some unreliably.
    Most,
    /// NTFS and anything else: players do not read it.
    None,
}

pub fn player_support(file_system: &str) -> PlayerSupport {
    match file_system.trim().to_ascii_lowercase().as_str() {
        "fat32" | "vfat" | "msdos" | "fat" => PlayerSupport::All,
        "exfat" => PlayerSupport::NewerOnly,
        "hfs" | "hfs+" | "hfsplus" => PlayerSupport::Most,
        _ => PlayerSupport::None,
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    pub mount: String,
    pub name: String,
    pub file_system: String,
    pub total: u64,
    pub free: u64,
    pub removable: bool,
    pub support: PlayerSupport,
    /// A PIONEER folder is already on the drive (an earlier export, possibly empty).
    pub has_pioneer: bool,
}

/// A warning when players cannot read the drive a folder is on. `None` when they can, or when the
/// drive is not in the list.
pub fn unreadable_warning(folder: &str, drives: &[Drive]) -> Option<String> {
    let norm = |s: &str| s.replace('\\', "/").trim_end_matches('/').to_lowercase() + "/";
    let folder = norm(folder);
    // The longest match: on a Mac every path is also under "/".
    let d = drives.iter().filter(|d| folder.starts_with(&norm(&d.mount))).max_by_key(|d| d.mount.len())?;
    (d.support == PlayerSupport::None).then(|| {
        format!(
            "warning: {} is formatted as {}, which Pioneer players cannot read. Use a FAT32 or exFAT drive (formatting erases it).",
            d.mount, d.file_system
        )
    })
}

/// One line per drive for the CLI.
pub fn describe(d: &Drive) -> String {
    let gb = |b: u64| b as f64 / 1e9;
    let support = match d.support {
        PlayerSupport::All => "all Pioneer players",
        PlayerSupport::NewerOnly => "newer players only (CDJ-3000, XDJ-XZ and later)",
        PlayerSupport::Most => "most players (HFS+)",
        PlayerSupport::None => "not readable by players",
    };
    format!(
        "{:<4} {:<16} {:<6} {:>7.1} GB  {:>7.1} GB free  {}{}",
        d.mount,
        d.name,
        d.file_system,
        gb(d.total),
        gb(d.free),
        support,
        if d.has_pioneer { "  [PIONEER folder]" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exfat_is_for_newer_players_and_ntfs_for_none() {
        assert_eq!(player_support("exFAT"), PlayerSupport::NewerOnly);
        assert_eq!(player_support("FAT32"), PlayerSupport::All);
        assert_eq!(player_support("hfs"), PlayerSupport::Most);
        assert_eq!(player_support("NTFS"), PlayerSupport::None);
        assert_eq!(player_support(""), PlayerSupport::None);
    }

    #[test]
    fn a_drive_players_cannot_read_gets_a_warning() {
        let drive = |mount: &str, fs: &str| Drive {
            mount: mount.into(),
            name: String::new(),
            file_system: fs.into(),
            total: 0,
            free: 0,
            removable: false,
            support: player_support(fs),
            has_pioneer: false,
        };
        let win = [drive("C:\\", "NTFS"), drive("F:\\", "exFAT"), drive("G:\\", "NTFS")];
        assert!(unreadable_warning("g:\\Music", &win).unwrap().contains("NTFS"));
        assert_eq!(unreadable_warning("F:\\Music", &win), None);
        assert_eq!(unreadable_warning("Z:\\Music", &win), None);
        let mac = [drive("/", "apfs"), drive("/Volumes/USB", "exfat")];
        assert_eq!(unreadable_warning("/Volumes/USB/Music", &mac), None);
        assert!(unreadable_warning("/Volumes/USB2/Music", &mac).is_some());
    }

    #[test]
    fn a_drive_line_names_its_support_and_pioneer_folder() {
        let d = Drive {
            mount: "F:\\".into(),
            name: "PortableSSD".into(),
            file_system: "exFAT".into(),
            total: 2_000_000_000_000,
            free: 500_000_000_000,
            removable: false,
            support: PlayerSupport::NewerOnly,
            has_pioneer: true,
        };
        let line = describe(&d);
        assert!(line.contains("newer players only"));
        assert!(line.contains("[PIONEER folder]"));
        assert!(line.contains("2000.0 GB"));
    }
}
