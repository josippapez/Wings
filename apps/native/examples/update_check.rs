//! Checks a Windows release's files in a folder (the feed, its signature and the installer) as Wings checks them, which
//! `scripts/release-windows.sh` does before a release:
//!   update_check <folder>
//!
//! With the folder in WINGS_UPDATE_FROM instead, it stands in for the installed app beside it: it updates that Wings from
//! there, and the updated one opens with this one's arguments (`scripts/test-setup-windows.ps1`). WINGS_UPDATE_KEY is
//! the public key that signed the test's release.
use std::path::PathBuf;
use wings_native::updater;

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn run() -> updater::Result<()> {
    let from = std::env::var_os("WINGS_UPDATE_FROM").map(PathBuf::from);
    let folder = from.clone().or_else(|| std::env::args_os().nth(1).map(PathBuf::from)).ok_or("usage: update_check <folder>")?;
    let available = updater::check_folder(&folder, std::env::var("WINGS_UPDATE_KEY").ok().as_deref())?;
    println!("{} is Wings {}, signed and whole", available.release.artifact, available.release.version);
    if from.is_some() {
        updater::mark_running();
        let prepared = updater::prepare_folder(&folder, &available)?;
        cannot_be_swapped()?;
        prepared.launch_installer()?;
        println!("The installer waits for this program to end");
    }
    Ok(())
}

/// Nothing changes or moves the installer between its check and its run.
fn cannot_be_swapped() -> updater::Result<()> {
    let updates = wings_native::data_dir::state_file().ok_or("No data folder")?.with_file_name("updates");
    for folder in std::fs::read_dir(updates).map_err(|error| error.to_string())?.flatten() {
        let setup = folder.path().join("setup.exe");
        if std::fs::OpenOptions::new().write(true).open(&setup).is_ok() || std::fs::rename(&setup, setup.with_extension("old")).is_ok() {
            return Err(format!("{} can be swapped", setup.display()));
        }
    }
    Ok(())
}
