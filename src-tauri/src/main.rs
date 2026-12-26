// Tornamesa: get a music drive ready for Pioneer DJ players with no laptop.
// The window and the command line both list drives, scan a music folder and prepare a drive.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analyze;
mod anlz;
mod audio;
mod automix;
mod beats;
mod brain;
mod console;
mod drives;
mod export;
mod key;
mod library;
mod live;
mod macros;
mod pdb;
mod pdb_defaults;
mod prepared;
mod rekordbox_xml;
mod serato;
mod tracks;
mod waveform;

use drives::{player_support, Drive};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use sysinfo::Disks;
use tauri::Emitter;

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

#[derive(Clone, serde::Serialize)]
struct ScanProgress {
    done: usize,
    total: usize,
}

/// Async so the scan runs off the UI thread; progress arrives as "scan-progress" events.
#[tauri::command]
async fn scan(app: tauri::AppHandle, folder: String, mode: String, rekordbox_xml: Option<String>) -> Result<tracks::Report, String> {
    let opts = tracks::Options {
        folder: folder.into(),
        mode: mode.parse()?,
        rekordbox_xml: rekordbox_xml.filter(|s| !s.trim().is_empty()).map(Into::into),
    };
    tauri::async_runtime::spawn_blocking(move || {
        tracks::scan(&opts, &|done, total| {
            let _ = app.emit("scan-progress", ScanProgress { done, total });
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The stop switch of the run in progress, if there is one: one at a time.
#[derive(Default)]
struct Running(Mutex<Option<Arc<AtomicBool>>>);

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DriveCheck {
    #[serde(flatten)]
    check: export::Check,
    /// Players cannot read this drive's format.
    warning: Option<String>,
}

#[tauri::command]
fn check(folder: String) -> Result<DriveCheck, String> {
    Ok(DriveCheck {
        check: export::check(Path::new(&folder))?,
        warning: list_drives().ok().and_then(|d| drives::unreadable_warning(&folder, &d)),
    })
}

/// Writes the drive's `PIONEER` folder; progress arrives as "prepare-progress" events.
#[tauri::command]
async fn prepare(
    app: tauri::AppHandle,
    running: tauri::State<'_, Running>,
    folder: String,
    mode: String,
    rekordbox_xml: Option<String>,
    beats: bool,
    replace: bool,
) -> Result<export::Report, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let opts = export::Options {
        scan: tracks::Options {
            folder: folder.into(),
            mode: mode.parse()?,
            rekordbox_xml: rekordbox_xml.filter(|s| !s.trim().is_empty()).map(Into::into),
        },
        write: true,
        replace,
        limit: None,
        beats,
        stop: stop.clone(),
    };
    {
        let mut now = running.0.lock().map_err(|e| e.to_string())?;
        if now.is_some() {
            return Err("already preparing a drive".into());
        }
        *now = Some(stop);
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        export::prepare(&opts, &|done, total| {
            let _ = app.emit("prepare-progress", ScanProgress { done, total });
        })
    })
    .await;
    *running.0.lock().map_err(|e| e.to_string())? = None;
    result.map_err(|e| e.to_string())?
}

#[tauri::command]
fn stop(running: tauri::State<'_, Running>) {
    if let Ok(Some(s)) = running.0.lock().as_deref() {
        s.store(true, Ordering::Relaxed);
    }
}

/// Value after a flag: `--mode auto`.
fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn cli_scan(args: &[String]) -> Result<(), String> {
    let folder = flag_value(args, "--scan").ok_or("usage: tornamesa --scan <folder> [--mode mixed|serato|auto] [--rekordbox-xml <file>] [--json]")?;
    let opts = tracks::Options {
        folder: folder.into(),
        mode: flag_value(args, "--mode").unwrap_or_else(|| "mixed".into()).parse()?,
        rekordbox_xml: flag_value(args, "--rekordbox-xml").map(Into::into),
    };
    let report = tracks::scan(&opts, &|done, total| {
        if done % 1000 == 0 || done == total {
            eprint!("\r{done}/{total} files");
        }
    })?;
    eprintln!();
    if args.iter().any(|a| a == "--json") {
        println!("{}", serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?);
    } else {
        print!("{}", tracks::summary(&report));
    }
    Ok(())
}

fn cli_prepare(args: &[String]) -> Result<(), String> {
    let folder = flag_value(args, "--prepare").ok_or(
        "usage: tornamesa --prepare <folder> [--mode mixed|serato|auto] [--rekordbox-xml <file>] [--limit N] [--beats] [--write [--replace]] [--json]",
    )?;
    let has = |f: &str| args.iter().any(|a| a == f);
    let opts = export::Options {
        scan: tracks::Options {
            folder: folder.into(),
            mode: flag_value(args, "--mode").unwrap_or_else(|| "mixed".into()).parse()?,
            rekordbox_xml: flag_value(args, "--rekordbox-xml").map(Into::into),
        },
        write: has("--write"),
        replace: has("--replace"),
        beats: has("--beats"),
        limit: flag_value(args, "--limit").map(|n| n.parse().map_err(|_| format!("--limit needs a number, got {n}"))).transpose()?,
        ..Default::default()
    };
    let folder = std::path::absolute(&opts.scan.folder).unwrap_or_else(|_| opts.scan.folder.clone());
    if let Some(w) = list_drives().ok().and_then(|d| drives::unreadable_warning(&folder.to_string_lossy(), &d)) {
        eprintln!("{w}");
    }
    let report = export::prepare(&opts, &|done, total| eprint!("\r{done}/{total} tracks"))?;
    eprintln!();
    if has("--json") {
        println!("{}", serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?);
    } else {
        print!("{}", export::summary(&report));
    }
    Ok(())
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
    if args.iter().any(|a| a == "--scan") {
        if let Err(e) = cli_scan(&args) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if args.iter().any(|a| a == "--prepare") {
        if let Err(e) = cli_prepare(&args) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if args.iter().any(|a| a == "--version") {
        println!("tornamesa {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    tauri::Builder::default()
        .manage(Running::default())
        .manage(brain::Brain::default())
        .manage(analyze::Analyze::default())
        .manage(macros::Macros::default())
        .manage(live::Live::default())
        .manage(console::Console::default())
        .invoke_handler(tauri::generate_handler![
            drives,
            scan,
            check,
            prepare,
            stop,
            live::live_library,
            live::live_cards,
            live::live_open,
            live::live_close,
            live::live_cover,
            live::live_load,
            live::live_deck,
            live::live_mixer,
            live::live_pad,
            live::live_pad_load,
            live::live_state,
            analyze::analyze_all,
            brain::brain_state,
            brain::brain_open,
            brain::brain_done,
            brain::brain_ask,
            macros::macro_plan,
            macros::macro_apply,
            macros::macro_last,
            macros::macro_undo,
            macros::macro_remove_empty,
            macros::macro_copies,
            macros::macro_set_aside,
            automix::automix,
            automix::automix_now,
            console::console_ports,
            console::console_open,
            console::console_state,
            console::console_learn,
            console::console_heard,
            console::console_forget
        ])
        .run(tauri::generate_context!())
        .expect("error while running Tornamesa");
}
