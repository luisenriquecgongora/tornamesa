// Tornamesa: get a music drive ready for Pioneer DJ players with no laptop.
// Read-only so far: it lists drives and whether players can read them.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod drives;

use drives::{player_support, Drive};
use std::path::Path;
use sysinfo::Disks;

fn list_drives() -> Result<Vec<Drive>, String> {
    let disks = Disks::new_with_refreshed_list().map_err(|e| format!("could not list drives: {e}"))?;
    let mut out: Vec<Drive> = disks
        .iter()
        .map(|d| {
            let mount = d.mount_point().to_string_lossy().to_string();
            let file_system = d.file_system().to_string_lossy().to_string();
            Drive {
                has_pioneer: Path::new(&mount).join("PIONEER").is_dir(),
                support: player_support(&file_system),
                name: d.name().to_string_lossy().to_string(),
                total: d.total_space(),
                free: d.available_space(),
                removable: d.is_removable(),
                mount,
                file_system,
            }
        })
        .collect();
    out.sort_by(|a, b| a.mount.cmp(&b.mount));
    Ok(out)
}

#[tauri::command]
fn drives() -> Result<Vec<Drive>, String> {
    list_drives()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--drives") {
        match list_drives() {
            Ok(list) => list.iter().for_each(|d| println!("{}", drives::describe(d))),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if args.iter().any(|a| a == "--version") {
        println!("tornamesa {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![drives])
        .run(tauri::generate_context!())
        .expect("error while running Tornamesa");
}
