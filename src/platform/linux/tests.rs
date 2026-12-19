use super::*;

#[test]
fn executable_clients_and_flatpak_argument_boundaries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let client = dir.path().join("osu-2026.1215.AppImage");
    fs::write(&client, b"fixture")?;
    fs::set_permissions(&client, fs::Permissions::from_mode(0o600))?;
    assert!(!valid_client(&client));
    fs::set_permissions(&client, fs::Permissions::from_mode(0o700))?;
    assert!(valid_client(&client));
    assert!(!appimage(Path::new("osufun.AppImage")));
    let files = [
        PathBuf::from("/tmp/谱面 1.osz"),
        PathBuf::from("/tmp/A $B.osz"),
    ];
    let direct = import_command(&client, &files);
    assert_eq!(direct.get_program(), client.as_os_str());
    assert!(direct.get_args().eq(files.iter().map(|f| f.as_os_str())));
    let cmd = import_command(Path::new("/tmp/sh.ppy.osu.desktop"), &files);
    assert_eq!(cmd.get_program(), "flatpak");
    assert!(cmd.get_args().eq([
        "run",
        "--file-forwarding",
        "sh.ppy.osu",
        "@@",
        "/tmp/谱面 1.osz",
        "/tmp/A $B.osz",
        "@@"
    ]));
    Ok(())
}

#[test]
fn separate_flatpak_and_native_storage_when_both_exist() {
    let home = dirs::home_dir().unwrap();
    let flat = home.join(".var/app/sh.ppy.osu/data/osu");
    let native = dirs::data_local_dir().unwrap().join("osu");
    assert_eq!(
        storage_paths(Some(Path::new("/bin/sh.ppy.osu"))),
        std::slice::from_ref(&flat)
    );
    assert_eq!(
        storage_paths(Some(Path::new("/bin/osu!"))),
        std::slice::from_ref(&native)
    );
    assert_eq!(storage_paths(None), [native, flat]);
}

#[test]
fn desktop_entry_quotes_paths_and_rejects_additional_lines() {
    let entry = desktop_entry(Path::new("/opt/Game Tools/100% $osu")).unwrap();
    assert!(entry.contains(r#"Exec="/opt/Game Tools/100%% \\$osu""#));
    assert!(desktop_entry(Path::new("/tmp/file\nExec=second")).is_err());
}
