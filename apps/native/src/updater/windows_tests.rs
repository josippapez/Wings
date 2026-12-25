use super::*;
use crate::updater::{
    APP, Channel, Release, check_with,
    tests::{Fixture, signed, temp},
};
use sha2::{Digest, Sha256};
use std::sync::Mutex;

fn fixture(change: impl FnOnce(&mut Release)) -> Fixture {
    let setup = vec![7; 1000];
    let mut release = Release {
        bundle_identifier: APP.bundle_identifier.into(),
        version: "0.3.0".into(),
        platform: PLATFORM.into(),
        artifact: format!("{}-0.3.0-windows-x86_64-setup.exe", APP.archive),
        size: setup.len() as u64,
        sha256: format!("{:x}", Sha256::digest(&setup)),
        notes: String::new(),
        server_version: None,
    };
    change(&mut release);
    let manifest = serde_json::to_vec(&release).unwrap();
    let (key, signature) = signed(&manifest, 1);
    Fixture { manifest, signature, key, archive: setup, calls: Mutex::new(Vec::new()) }
}

fn checked(f: &Fixture, channel: Channel) -> Result<Option<Available>> {
    check_with(f, &f.key, "0.2.0", PLATFORM, channel)
}

fn asked(f: &Fixture) -> Vec<String> {
    let mut asked: Vec<_> = f.calls.lock().unwrap().iter().map(|url| url.split_once("/releases/").unwrap().1.into()).collect();
    asked.sort();
    asked
}

#[test]
fn windows_looks_only_at_the_betas_feed_on_either_channel() {
    for channel in [Channel::Stable, Channel::Preview] {
        let f = fixture(|_| {});
        assert_eq!(checked(&f, channel).unwrap().unwrap().release.version, "0.3.0");
        let feed = format!("download/windows-beta/{}-windows-x86_64.json", APP.feed);
        assert_eq!(asked(&f), [feed.clone(), format!("{feed}.sig")]);
    }
}

#[test]
fn a_mac_never_takes_a_windows_release_nor_windows_a_macs() {
    assert!(check_with(&fixture(|_| {}), &fixture(|_| {}).key, "0.2.0", "darwin-aarch64", Channel::Stable).is_err());
    for change in [
        |r: &mut Release| r.platform = "darwin-aarch64".into(),
        |r: &mut Release| r.artifact = format!("{}-0.3.0-windows-x86_64.app.tar.gz", APP.archive),
        |r: &mut Release| r.artifact = "../setup.exe".into(),
        |r: &mut Release| r.bundle_identifier = "dev.wings.other".into(),
    ] {
        assert!(checked(&fixture(change), Channel::Stable).is_err());
    }
}

#[test]
fn windows_refuses_an_unsigned_feed_and_passes_over_older_versions() {
    let mut f = fixture(|_| {});
    f.manifest = b"not even JSON".to_vec();
    assert!(checked(&f, Channel::Stable).unwrap_err().contains("authentication"));
    for version in ["0.2.0", "0.1.9"] {
        let f = fixture(|r| {
            r.version = version.into();
            r.artifact = format!("{}-{version}-windows-x86_64-setup.exe", APP.archive);
        });
        assert!(checked(&f, Channel::Stable).unwrap().is_none());
    }
}

#[test]
fn the_setup_is_downloaded_from_the_versions_own_release_and_checked() {
    let mut f = fixture(|_| {});
    let available = checked(&f, Channel::Stable).unwrap().unwrap();
    assert!(available.release.page().ends_with("/releases/tag/windows-v0.3.0"));
    let dir = temp();
    let updates = dir.path().join("updates");
    fs::create_dir_all(updates.join(".wings-update-old")).unwrap();
    f.calls.lock().unwrap().clear();
    let prepared = prepare_in(&updates, &available, dir.path(), &f, |_| {}).unwrap();
    assert_eq!(asked(&f), [format!("download/windows-v0.3.0/{}-0.3.0-windows-x86_64-setup.exe", APP.archive)]);
    assert_eq!(fs::read(prepared.directory.path().join(SETUP)).unwrap(), f.archive);
    assert!(!updates.join(".wings-update-old").exists(), "an earlier update's leftovers go");
    drop(prepared);
    assert_eq!(fs::read_dir(&updates).unwrap().count(), 0, "one that isn't installed leaves nothing");

    f.archive[20] ^= 1;
    assert!(prepare_in(&updates, &available, dir.path(), &f, |_| {}).unwrap_err().contains("digest"));
    f.archive.pop();
    assert!(prepare_in(&updates, &available, dir.path(), &f, |_| {}).unwrap_err().contains("size"));
    assert_eq!(fs::read_dir(&updates).unwrap().count(), 0);
}

/// What `scripts/release-windows.sh` asks of a release before it prints how to publish it.
#[test]
fn a_release_in_a_folder_is_checked_as_the_app_checks_it() {
    use crate::updater::check_folder;
    let f = fixture(|_| {});
    let dir = temp();
    let feed = format!("{}-windows-x86_64.json", APP.feed);
    let setup = dir.path().join(format!("{}-0.3.0-windows-x86_64-setup.exe", APP.archive));
    fs::write(dir.path().join(&feed), &f.manifest).unwrap();
    fs::write(dir.path().join(format!("{feed}.sig")), &f.signature).unwrap();
    fs::write(&setup, &f.archive).unwrap();
    assert_eq!(check_folder(dir.path(), Some(&f.key)).unwrap().release.version, "0.3.0");
    assert!(check_folder(dir.path(), None).is_err(), "not signed with Wings' own key");
    fs::write(&setup, "another").unwrap();
    assert!(check_folder(dir.path(), Some(&f.key)).unwrap_err().contains("size"));
    fs::remove_file(&setup).unwrap();
    assert!(check_folder(dir.path(), Some(&f.key)).is_err());
}

#[test]
fn only_a_copy_with_its_uninstaller_beside_it_updates_itself() {
    let dir = temp();
    let exe = dir.path().join("wings-native.exe");
    assert_eq!(installed_at(&exe).unwrap_err(), UNPACKED);
    fs::write(dir.path().join("unins000.exe"), "").unwrap();
    assert_eq!(installed_at(&exe).unwrap(), dir.path());
}

#[test]
fn the_setup_runs_silently_into_the_folder_wings_is_in() {
    let args = setup_args(Path::new("/updates/one"), Path::new("/programs/My Wings"));
    let log = Path::new("/updates/one").join(LOG);
    let expected = [
        "/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/NOCANCEL", "/DIR=/programs/My Wings",
        &format!("/LOG={}", log.display()), "/UPDATE=/updates/one",
    ];
    assert_eq!(args, expected);
}

/// Wings only closes for a setup that runs.
#[cfg(unix)]
#[test]
fn a_setup_that_ends_or_never_starts_is_an_error_and_one_that_waits_is_not() {
    let dir = temp();
    let run = |script: &str, limit| {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]).current_dir(dir.path());
        start(&mut command, dir.path(), limit)
    };
    assert!(run("exit 3", Duration::from_secs(20)).unwrap_err().contains("couldn't start (exit status: 3)"));
    assert!(run("sleep 1", Duration::from_millis(60)).unwrap_err().contains("didn't start"));
    run("touch waiting; sleep 1", Duration::from_secs(20)).unwrap();
}

/// The folder a setup that closed Wings for `version` leaves.
fn left(updates: &Path, version: &str) -> PathBuf {
    let directory = updates.join(".wings-update-a");
    fs::create_dir_all(&directory).unwrap();
    let plan = Plan { version: version.into(), args: vec!["--project".into(), "my project".into()], folder: "/work".into() };
    fs::write(directory.join(PLAN), serde_json::to_vec(&plan).unwrap()).unwrap();
    directory
}

#[test]
fn wings_opens_again_with_the_arguments_and_folder_it_had() {
    let updates = temp();
    let directory = left(updates.path(), "0.3.0");
    let restart = restart(directory.clone(), updates.path(), "0.3.0").unwrap();
    let args = vec!["--project".into(), "my project".into()];
    assert_eq!(restart, Restart { args, directory, folder: "/work".into(), failed: None });
}

#[test]
fn an_update_that_left_the_old_version_says_why() {
    let updates = temp();
    let directory = left(updates.path(), "0.3.0");
    let failed = |directory: &Path| restart(directory.into(), updates.path(), "0.2.0").unwrap().failed.unwrap();
    let message = failed(&directory);
    assert!(message.contains("You still have Wings 0.2.0. The installer stopped"), "{message}");
    assert!(message.contains(LOG), "{message}");
    fs::write(directory.join("reason"), "wings.exe is in use.").unwrap();
    assert!(failed(&directory).contains("You still have Wings 0.2.0. wings.exe is in use."));
}

#[test]
fn a_folder_the_app_did_not_make_is_not_read_as_an_update() {
    let updates = temp();
    let elsewhere = temp();
    assert_eq!(restart(left(elsewhere.path(), "0.3.0"), updates.path(), "0.3.0"), None);
    let other = updates.path().join("other");
    fs::rename(left(updates.path(), "0.3.0"), &other).unwrap();
    assert_eq!(restart(other, updates.path(), "0.3.0"), None);
    let empty = updates.path().join(".wings-update-empty");
    fs::create_dir(&empty).unwrap();
    assert_eq!(restart(empty, updates.path(), "0.3.0"), None, "without a plan");
}
