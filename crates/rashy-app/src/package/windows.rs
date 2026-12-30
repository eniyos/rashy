//! Per-user Windows setup. The release asset is the application itself.
use anyhow::{Context, Result};
use std::{
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use windows::{
    Win32::{
        System::Com::*,
        UI::Shell::{IShellLinkW, ShellLink},
    },
    core::{HSTRING, Interface},
};
pub const ASSET: &str = "Rashy-Setup.exe";

pub fn installed_path() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Missing LocalAppData")?)
            .join("Programs")
            .join("Rashy")
            .join("rashy.exe"),
    )
}

pub fn updates_dir() -> Result<PathBuf> {
    Ok(installed_path()?.parent().context("Missing installation folder")?.join("Updates"))
}

/// Retries brief Windows Defender / sharing locks when moving freshly written executables.
pub fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut last_err = None;
    for attempt in 0..15 {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let retryable = err.kind() == std::io::ErrorKind::PermissionDenied
                    || matches!(err.raw_os_error(), Some(5 | 32));
                if !retryable || attempt == 14 {
                    return Err(err);
                }
                last_err = Some(err);
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

fn copy_app(source: &Path, target: &Path, shortcut: &Path) -> Result<()> {
    let folder = target.parent().context("Missing installation folder")?;
    fs::create_dir_all(folder).context("Could not create the installation directory")?;
    fs::create_dir_all(shortcut.parent().context("Missing Start menu")?).context("Could not create the Start menu directory")?;
    let temp = target.with_extension(format!("{}.tmp", std::process::id()));
    fs::copy(source, &temp).context("Could not copy the application into the installation directory")?;
    if let Err(err) = rename_with_retry(&temp, target) {
        let _ = fs::remove_file(&temp);
        return Err(err).context("Close Rashy and try setup again");
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().context("Could not initialize Windows shortcuts")?;
        let result = (|| -> Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(target))?;
            link.SetWorkingDirectory(&HSTRING::from(folder))?;
            link.cast::<IPersistFile>()?
                .Save(&HSTRING::from(shortcut), true)?;
            Ok(())
        })();
        CoUninitialize();
        result.context("Could not save the Start menu shortcut")
    }
}

/// Explorer may give setup a private console that has already been detached.
/// Do not duplicate invalid console handles into the installed GUI process.
pub fn launch_app(target: &Path) -> Result<()> {
    Command::new(target)
        .current_dir(target.parent().context("Missing application directory")?)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .spawn()
        .with_context(|| format!("Could not launch {}", target.display()))?;
    Ok(())
}

pub fn setup(source: &Path, launch: bool) -> Result<()> {
    let target = installed_path()?;
    let shortcut = PathBuf::from(std::env::var_os("APPDATA").context("Missing AppData")?)
        .join(r"Microsoft\Windows\Start Menu\Programs\Rashy.lnk");
    copy_app(source, &target, &shortcut)?;
    if launch {
        launch_app(&target)?;
    }
    Ok(())
}

pub fn is_setup(path: &Path) -> bool {
    path.file_name().and_then(|f| f.to_str()).is_some_and(|s| {
        s.eq_ignore_ascii_case(ASSET) || s.to_ascii_lowercase().starts_with("rashy-setup (")
    })
}

pub fn report_error(error: &anyhow::Error) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(format!("{error:#}")),
            windows::core::w!("Rashy setup"),
            MB_ICONERROR,
        );
    }
}

#[test]
fn install_and_replace_in_isolated_profile() -> Result<()> {
    let folder = std::env::temp_dir().join(format!("rashy-package-{}", std::process::id()));
    fs::create_dir(&folder)?;
    let source = folder.join(ASSET);
    let target = folder.join("app").join("rashy.exe");
    let link = folder.join("Start Menu").join("Rashy.lnk");
    for data in [b"old", b"new"] {
        fs::write(&source, data)?;
        copy_app(&source, &target, &link)?;
        assert_eq!(fs::read(&target)?, data);
        assert!(link.metadata()?.len() > 0);
    }
    fs::remove_dir_all(folder)?;
    Ok(())
}
