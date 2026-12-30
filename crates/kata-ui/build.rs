use std::path::{Path, PathBuf};
use std::process::Command;

fn parse_version_parts(ver: &str) -> (u16, u16, u16, u16) {
    let mut nums = ver
        .split(['.', '-', '+'])
        .filter_map(|p| p.parse::<u16>().ok());
    (
        nums.next().unwrap_or(0),
        nums.next().unwrap_or(0),
        nums.next().unwrap_or(0),
        nums.next().unwrap_or(0),
    )
}

fn try_run(cmd: &mut Command) -> bool {
    cmd.status().is_ok_and(|s| s.success())
}

fn compile_windows_resources(rc_path: &Path, out_dir: &Path) -> Result<PathBuf, String> {
    let res_path = out_dir.join("appicon.res");
    let obj_path = out_dir.join("appicon.o");

    // Zig-First: `zig rc` handles UTF-8 (/c 65001) cleanly on Linux/macOS/Windows.
    let mut zig_cmd = Command::new("zig");
    zig_cmd
        .args(["rc", "/c", "65001", "/fo"])
        .arg(&res_path)
        .arg("--")
        .arg(rc_path);
    if try_run(&mut zig_cmd) && res_path.is_file() {
        return Ok(res_path);
    }

    // Fallback: MinGW windres (produces COFF .o for GNU linker).
    for tool in ["x86_64-w64-mingw32-windres", "windres"] {
        let mut wr = Command::new(tool);
        wr.args(["-c", "65001", "-O", "coff", "-i"])
            .arg(rc_path)
            .arg("-o")
            .arg(&obj_path);
        if try_run(&mut wr) && obj_path.is_file() {
            return Ok(obj_path);
        }
    }

    // Fallback: MSVC rc.exe.
    let mut rc = Command::new("rc.exe");
    rc.args(["/nologo", "/c", "65001", "/fo"])
        .arg(&res_path)
        .arg(rc_path);
    if try_run(&mut rc) && res_path.is_file() {
        return Ok(res_path);
    }

    Err(format!(
        "failed to compile Windows resources {} (tried zig rc, windres, rc.exe)",
        rc_path.display()
    ))
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/appicon.ico");
    println!("cargo:rerun-if-changed=../../Cargo.toml");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let ico_path = manifest_dir.join("assets").join("appicon.ico");
    if !ico_path.is_file() {
        panic!("missing Windows icon asset: {}", ico_path.display());
    }
    let ico_rc_path = ico_path.display().to_string().replace('\\', "\\\\");
    let pkg_ver = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.0.0".to_string());
    let (v1, v2, v3, v4) = parse_version_parts(&pkg_ver);
    let rc_content = format!(
        r#"1 ICON "{ico_rc_path}"

1 VERSIONINFO
FILEVERSION {v1},{v2},{v3},{v4}
PRODUCTVERSION {v1},{v2},{v3},{v4}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x00040004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "LanKe Contributors"
            VALUE "FileDescription", "LanKe Go Studio"
            VALUE "FileVersion", "{pkg_ver}"
            VALUE "InternalName", "lanke"
            VALUE "OriginalFilename", "lanke.exe"
            VALUE "ProductName", "LanKe"
            VALUE "ProductVersion", "{pkg_ver}"
        END
        BLOCK "080404B0"
        BEGIN
            VALUE "CompanyName", "LanKe Contributors"
            VALUE "FileDescription", "烂柯棋道 围棋工作台"
            VALUE "FileVersion", "{pkg_ver}"
            VALUE "InternalName", "lanke"
            VALUE "OriginalFilename", "lanke.exe"
            VALUE "ProductName", "烂柯棋道"
            VALUE "ProductVersion", "{pkg_ver}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200, 0x0804, 1200
    END
END
"#
    );

    let rc_path = out_dir.join("appicon.rc");
    std::fs::write(&rc_path, rc_content).expect("write appicon.rc");

    match compile_windows_resources(&rc_path, &out_dir) {
        Ok(res_file) => {
            println!("cargo:rustc-link-arg-bin=lanke={}", res_file.display());
        }
        Err(err) => panic!("{err}"),
    }
}
