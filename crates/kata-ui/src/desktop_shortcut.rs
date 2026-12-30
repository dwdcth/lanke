//! Cross-platform desktop & app-menu shortcut helper (Linux XDG `.desktop`,
//! Windows `.lnk`). Pure Rust / zero `cpui` imports.

#[cfg(any(target_os = "linux", target_os = "windows", test))]
use std::path::Path;
use std::path::PathBuf;

use kata_core::Lang;

#[cfg(target_os = "linux")]
const APP_ICON_PNG: &[u8] = include_bytes!("../assets/appicon.png");

/// Canonical application ID shared across `Options::app_id`, Linux `.desktop`
/// filename, and `StartupWMClass` so Wayland compositors resolve the app icon.
pub const APP_ID: &str = "io.github.dwdcth.lanke";

#[cfg(any(target_os = "linux", test))]
const LINUX_DESKTOP_FILENAME: &str = "LanKe.desktop";

/// Returns whether desktop shortcut creation is supported on the current OS.
pub fn is_supported_platform() -> bool {
    cfg!(any(target_os = "linux", target_os = "windows"))
}

/// Localized display name for desktop/menu shortcuts (ASCII fallback on non-Chinese locales).
pub fn localized_shortcut_name(lang: Lang) -> &'static str {
    match lang {
        Lang::ZhCn => "烂柯棋道",
        Lang::ZhTw => "爛柯棋道",
        _ => "LanKe",
    }
}

#[cfg(any(target_os = "windows", test))]
#[allow(dead_code)]
fn localized_shortcut_description(lang: Lang) -> &'static str {
    match lang {
        Lang::ZhCn => "烂柯棋道 · 围棋 AI 分析与学棋工作台",
        Lang::ZhTw => "爛柯棋道 · 圍棋 AI 分析與學棋工作台",
        _ => "LanKe Go Studio",
    }
}

#[cfg(target_os = "windows")]
fn resolve_windows_known_desktop_dir() -> Option<PathBuf> {
    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // FOLDERID_Desktop: {B4BFCC3A-DB2C-424C-B029-7FE99A87C641}
    const FOLDERID_DESKTOP: Guid = Guid {
        data1: 0xB4BF_CC3A,
        data2: 0xDB2C,
        data3: 0x424C,
        data4: [0xB0, 0x29, 0x7F, 0xE9, 0x9A, 0x87, 0xC6, 0x41],
    };

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(
            rfid: *const Guid,
            dw_flags: u32,
            h_token: *mut core::ffi::c_void,
            ppsz_path: *mut *mut u16,
        ) -> i32;
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(pv: *mut core::ffi::c_void);
    }

    use std::os::windows::ffi::OsStringExt;
    let mut ptr: *mut u16 = std::ptr::null_mut();
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_DESKTOP, 0, std::ptr::null_mut(), &mut ptr) };
    if hr != 0 || ptr.is_null() {
        if !ptr.is_null() {
            unsafe { CoTaskMemFree(ptr.cast()) };
        }
        return None;
    }
    let mut len = 0usize;
    unsafe {
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(ptr, len);
        let os = std::ffi::OsString::from_wide(slice);
        CoTaskMemFree(ptr.cast());
        if os.is_empty() {
            None
        } else {
            Some(PathBuf::from(os))
        }
    }
}

/// Fast filesystem-only check (no subprocesses) for whether a desktop shortcut already exists.
pub fn desktop_shortcut_exists_fast() -> bool {
    #[cfg(target_os = "linux")]
    {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return false;
        };
        let xdg_config = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let desktop_dir = resolve_linux_desktop_dir(&home, &xdg_config);
        desktop_shortcut_exists_in(&desktop_dir)
    }
    #[cfg(target_os = "windows")]
    {
        let candidates = ["LanKe.lnk", "烂柯棋道.lnk", "爛柯棋道.lnk"];
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(known) = resolve_windows_known_desktop_dir() {
            dirs.push(known);
        }
        if let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
            let p = PathBuf::from(profile);
            dirs.push(p.join("Desktop"));
            dirs.push(p.join("桌面"));
        }
        for key in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
            if let Some(od) = std::env::var_os(key).filter(|v| !v.is_empty()) {
                let p = PathBuf::from(od);
                dirs.push(p.join("Desktop"));
                dirs.push(p.join("桌面"));
            }
        }
        dirs.into_iter()
            .any(|d| candidates.iter().any(|name| d.join(name).is_file()))
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        true
    }
}

#[cfg(any(target_os = "linux", test))]
fn desktop_shortcut_exists_in(desktop_dir: &Path) -> bool {
    desktop_dir.join(LINUX_DESKTOP_FILENAME).is_file()
}

/// Parse `XDG_DESKTOP_DIR=...` from `user-dirs.dirs` content, expanding `$HOME` / `${HOME}`.
#[cfg(any(target_os = "linux", test))]
fn parse_xdg_desktop_dir(content: &str, home: &Path) -> Option<PathBuf> {
    let home_str = home.to_str()?;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("XDG_DESKTOP_DIR=") else {
            continue;
        };
        let raw = rest.trim().trim_matches('"').trim_matches('\'');
        if raw.is_empty() {
            continue;
        }
        let expanded = raw
            .replace("${HOME}", home_str)
            .replace("$HOME", home_str);
        if expanded.is_empty() || expanded == home_str {
            continue;
        }
        return Some(PathBuf::from(expanded));
    }
    None
}

#[cfg(target_os = "linux")]
fn resolve_linux_desktop_dir(home: &Path, xdg_config: &Path) -> PathBuf {
    let user_dirs = xdg_config.join("user-dirs.dirs");
    if let Ok(content) = std::fs::read_to_string(&user_dirs)
        && let Some(dir) = parse_xdg_desktop_dir(&content, home)
    {
        return dir;
    }
    let en = home.join("Desktop");
    if en.is_dir() {
        return en;
    }
    let zh = home.join("桌面");
    if zh.is_dir() {
        return zh;
    }
    en
}

/// Escape an executable path for an XDG `.desktop` `Exec=` quoted argument.
#[cfg(any(target_os = "linux", test))]
fn escape_xdg_exec_arg(path: &Path) -> String {
    let s = path.to_string_lossy();
    let mut out = String::with_capacity(s.len() + 4);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '`' => out.push_str("\\`"),
            '$' => out.push_str("\\$"),
            '%' => out.push_str("%%"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

#[cfg(any(target_os = "linux", test))]
fn render_desktop_entry(exe_path: &Path, icon_path: &Path) -> String {
    let exec = escape_xdg_exec_arg(exe_path);
    let icon = icon_path.to_string_lossy();
    format!(
        "[Desktop Entry]\n\
Type=Application\n\
Version=1.0\n\
Name=LanKe\n\
Name[zh_CN]=烂柯棋道\n\
Name[zh_TW]=爛柯棋道\n\
GenericName=Go Studio\n\
GenericName[zh_CN]=围棋工作台\n\
GenericName[zh_TW]=圍棋工作台\n\
Comment=Go/Baduk Analysis & Training Studio\n\
Comment[zh_CN]=围棋 AI 分析、对弈与学棋工作台\n\
Comment[zh_TW]=圍棋 AI 分析、對弈與學棋工作台\n\
Exec={exec} %f\n\
Icon={icon}\n\
Terminal=false\n\
Categories=Game;BoardGame;\n\
StartupWMClass={APP_ID}\n\
MimeType=application/x-go-sgf;\n"
    )
}

#[cfg(any(target_os = "linux", test))]
fn ensure_linux_app_entry_in(
    exe_path: &Path,
    data_home: &Path,
    icon_bytes: &[u8],
) -> Result<(PathBuf, String, bool), String> {
    let icon_dir = data_home
        .join("icons")
        .join("hicolor")
        .join("256x256")
        .join("apps");
    std::fs::create_dir_all(&icon_dir)
        .map_err(|e| format!("create icon dir {}: {e}", icon_dir.display()))?;
    let icon_path = icon_dir.join("lanke.png");
    let mut changed = false;
    if std::fs::read(&icon_path).ok().as_deref() != Some(icon_bytes) {
        kata_core::write_file_atomic(&icon_path, icon_bytes)
            .map_err(|e| format!("write icon {}: {e}", icon_path.display()))?;
        changed = true;
    }

    let apps_dir = data_home.join("applications");
    std::fs::create_dir_all(&apps_dir)
        .map_err(|e| format!("create applications dir {}: {e}", apps_dir.display()))?;
    let app_desktop = apps_dir.join(format!("{APP_ID}.desktop"));
    let content = render_desktop_entry(exe_path, &icon_path);
    if std::fs::read(&app_desktop).ok().as_deref() != Some(content.as_bytes()) {
        kata_core::write_file_atomic(&app_desktop, content.as_bytes())
            .map_err(|e| format!("write desktop entry {}: {e}", app_desktop.display()))?;
        changed = true;
    }
    Ok((app_desktop, content, changed))
}

#[cfg(any(target_os = "linux", test))]
fn install_linux_shortcuts_in(
    exe_path: &Path,
    data_home: &Path,
    desktop_dir: &Path,
    icon_bytes: &[u8],
) -> Result<(PathBuf, Option<PathBuf>), String> {
    let (app_desktop, content, _) = ensure_linux_app_entry_in(exe_path, data_home, icon_bytes)?;

    let desktop_file = if desktop_dir.is_dir() {
        let target = desktop_dir.join(LINUX_DESKTOP_FILENAME);
        kata_core::write_file_atomic(&target, content.as_bytes())
            .map_err(|e| format!("write desktop shortcut {}: {e}", target.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&target, perms)
                .map_err(|e| format!("chmod desktop shortcut {}: {e}", target.display()))?;
        }
        Some(target)
    } else {
        None
    };

    Ok((app_desktop, desktop_file))
}

/// Best-effort idempotent registration of the Linux XDG app icon and
/// `<APP_ID>.desktop` entry under `$XDG_DATA_HOME` so Wayland compositors
/// always resolve the taskbar/dock icon even if the user declines a desktop
/// shortcut. Never touches `~/Desktop`.
pub fn ensure_linux_app_icon_entry() {
    #[cfg(target_os = "linux")]
    {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let Some(home) = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
        else {
            return;
        };
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local").join("share"));
        if let Ok((_, _, true)) = ensure_linux_app_entry_in(&exe, &data_home, APP_ICON_PNG) {
            let apps_dir = data_home.join("applications");
            let _ = std::thread::Builder::new()
                .name("xdg-desktop-db".into())
                .spawn(move || {
                    let _ = std::process::Command::new("update-desktop-database")
                        .arg(apps_dir)
                        .output();
                });
        }
    }
}

/// Create or refresh desktop and app-menu shortcuts for the current executable.
pub fn create_or_update_shortcuts(lang: Lang) -> Result<PathBuf, String> {
    let _ = lang;
    #[cfg(target_os = "linux")]
    {
        let exe = std::env::current_exe()
            .map_err(|e| format!("failed to locate current executable: {e}"))?;
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| "HOME environment variable is not set".to_string())?;
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local").join("share"));
        let xdg_config = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"));
        let desktop_dir = resolve_linux_desktop_dir(&home, &xdg_config);

        let (app_desktop, desktop_file) =
            install_linux_shortcuts_in(&exe, &data_home, &desktop_dir, APP_ICON_PNG)?;
        // Best-effort MIME cache refresh so double-clicking .sgf files sees LanKe.
        let _ = std::process::Command::new("update-desktop-database")
            .arg(data_home.join("applications"))
            .output();
        if let Some(ref df) = desktop_file {
            // Best-effort GNOME trusted desktop icon marker (ignore if gio is absent).
            let _ = std::process::Command::new("gio")
                .args(["set", "--type=string"])
                .arg(df)
                .args(["metadata::trusted", "true"])
                .output();
            return Ok(df.clone());
        }
        Ok(app_desktop)
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let exe = std::env::current_exe()
            .map_err(|e| format!("failed to locate current executable: {e}"))?;
        let workdir = exe
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let name = localized_shortcut_name(lang);
        let desc = localized_shortcut_description(lang);

        let ps_script = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$target = $env:LANKE_SC_TARGET
$workdir = $env:LANKE_SC_WORKDIR
$name = $env:LANKE_SC_NAME
$desc = $env:LANKE_SC_DESC
$ws = New-Object -ComObject WScript.Shell
$desktop = [Environment]::GetFolderPath('Desktop')
$programs = [Environment]::GetFolderPath('Programs')
$oldNames = @('LanKe.lnk', '烂柯棋道.lnk', '爛柯棋道.lnk')
$dirs = @($desktop, $programs) | Where-Object { $_ -and (Test-Path -LiteralPath $_) }
$created = ''
foreach ($d in $dirs) {
    $lnkPath = Join-Path $d ($name + '.lnk')
    foreach ($old in $oldNames) {
        $oldPath = Join-Path $d $old
        if ($oldPath -ieq $lnkPath) { continue }
        if (Test-Path -LiteralPath $oldPath) {
            try {
                $existing = $ws.CreateShortcut($oldPath)
                if ($existing.TargetPath -ieq $target) {
                    Remove-Item -LiteralPath $oldPath -Force
                }
            } catch {}
        }
    }
    $tmpPath = Join-Path $d ('.lanke_sc_' + $PID + '_' + [guid]::NewGuid().ToString('N') + '.lnk')
    try {
        $sc = $ws.CreateShortcut($tmpPath)
        $sc.TargetPath = $target
        $sc.WorkingDirectory = $workdir
        $sc.IconLocation = "$target,0"
        $sc.Description = $desc
        $sc.Save()
        Move-Item -LiteralPath $tmpPath -Destination $lnkPath -Force
    } catch {
        if (Test-Path -LiteralPath $tmpPath) {
            Remove-Item -LiteralPath $tmpPath -Force -ErrorAction SilentlyContinue
        }
        throw
    }
    if (-not $created -and $d -eq $desktop) {
        $created = $lnkPath
    }
}
if (-not $created) {
    $created = Join-Path $programs ($name + '.lnk')
}
Write-Output $created
"#;

        let output = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                ps_script,
            ])
            .env("LANKE_SC_TARGET", &exe)
            .env("LANKE_SC_WORKDIR", &workdir)
            .env("LANKE_SC_NAME", name)
            .env("LANKE_SC_DESC", desc)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("failed to run powershell.exe: {e}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let detail = if !stderr.is_empty() { stderr } else { stdout };
            return Err(format!("PowerShell shortcut creation failed: {detail}"));
        }
        let printed = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if printed.is_empty() {
            return Err("PowerShell returned empty shortcut path".into());
        }
        Ok(PathBuf::from(printed))
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        Err("desktop shortcuts are managed by the macOS .app bundle".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_localized_shortcut_name_all_locales() {
        for lang in Lang::ALL {
            let name = localized_shortcut_name(lang);
            match lang {
                Lang::ZhCn => assert_eq!(name, "烂柯棋道"),
                Lang::ZhTw => assert_eq!(name, "爛柯棋道"),
                _ => {
                    assert_eq!(name, "LanKe");
                    assert!(name.is_ascii());
                }
            }
        }
    }

    #[test]
    fn test_parse_xdg_desktop_dir() {
        let home = Path::new("/home/tester");
        let sample = r#"
# XDG user dirs
XDG_DOWNLOAD_DIR="$HOME/Downloads"
XDG_DESKTOP_DIR="$HOME/桌面"
"#;
        assert_eq!(
            parse_xdg_desktop_dir(sample, home),
            Some(PathBuf::from("/home/tester/桌面"))
        );

        let braced = "XDG_DESKTOP_DIR=\"${HOME}/Desktop\"";
        assert_eq!(
            parse_xdg_desktop_dir(braced, home),
            Some(PathBuf::from("/home/tester/Desktop"))
        );

        let commented = "# XDG_DESKTOP_DIR=\"$HOME/Desktop\"\n";
        assert_eq!(parse_xdg_desktop_dir(commented, home), None);
    }

    #[test]
    fn test_render_desktop_entry_escapes_and_localizes() {
        let exe = Path::new("/opt/My \"LanKe\" 100%/bin/lanke");
        let icon = Path::new("/home/tester/.local/share/icons/hicolor/256x256/apps/lanke.png");
        let rendered = render_desktop_entry(exe, icon);
        assert!(rendered.contains("Name=LanKe\n"));
        assert!(rendered.contains("Name[zh_CN]=烂柯棋道\n"));
        assert!(rendered.contains("Name[zh_TW]=爛柯棋道\n"));
        assert!(rendered.contains("Exec=\"/opt/My \\\"LanKe\\\" 100%%/bin/lanke\" %f\n"));
        assert!(rendered.contains(&format!("Icon={}\n", icon.display())));
        assert!(rendered.contains(&format!("StartupWMClass={APP_ID}\n")));
    }

    #[test]
    fn test_ensure_linux_app_entry_is_idempotent_and_tracks_exe_move() {
        let base = std::env::temp_dir().join(format!(
            "lanke-app-entry-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let data_home = base.join("share");
        let desktop_dir = base.join("Desktop");
        std::fs::create_dir_all(&desktop_dir).expect("create desktop dir");

        let exe1 = base.join("bin1").join("lanke");
        let exe2 = base.join("bin2").join("lanke");
        let fake_png = b"\x89PNG\r\n\x1a\nFAKE";

        let (desktop1, content1, changed1) =
            ensure_linux_app_entry_in(&exe1, &data_home, fake_png).expect("first ensure");
        assert!(changed1);
        assert!(desktop1.is_file());
        assert_eq!(
            desktop1.file_name().and_then(|n| n.to_str()),
            Some("io.github.dwdcth.lanke.desktop")
        );
        assert!(data_home.join("icons/hicolor/256x256/apps/lanke.png").is_file());
        assert!(content1.contains(&format!("StartupWMClass={APP_ID}\n")));
        assert!(
            !desktop_shortcut_exists_in(&desktop_dir),
            "startup registration must never touch Desktop/"
        );

        let (_, _, changed2) =
            ensure_linux_app_entry_in(&exe1, &data_home, fake_png).expect("second ensure");
        assert!(!changed2, "identical icon and desktop entry must skip writes");

        let (_, content3, changed3) =
            ensure_linux_app_entry_in(&exe2, &data_home, fake_png).expect("moved exe ensure");
        assert!(changed3, "moved executable path must refresh .desktop entry");
        assert!(content3.contains(exe2.to_string_lossy().as_ref()));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_install_linux_shortcuts_in_temp_dir() {
        let base = std::env::temp_dir().join(format!(
            "lanke-shortcut-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let data_home = base.join("share");
        let desktop_dir = base.join("Desktop");
        std::fs::create_dir_all(&desktop_dir).expect("create desktop dir");

        let fake_exe = base.join("bin").join("lanke");
        let fake_png = b"\x89PNG\r\n\x1a\nFAKE";

        assert!(!desktop_shortcut_exists_in(&desktop_dir));
        let (app_desktop, desk_file) =
            install_linux_shortcuts_in(&fake_exe, &data_home, &desktop_dir, fake_png)
                .expect("install shortcuts");
        assert!(app_desktop.is_file());
        assert!(data_home.join("icons/hicolor/256x256/apps/lanke.png").is_file());
        let desk_file = desk_file.expect("desktop file");
        assert!(desk_file.is_file());
        assert!(desktop_shortcut_exists_in(&desktop_dir));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&desk_file).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o755);
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}
