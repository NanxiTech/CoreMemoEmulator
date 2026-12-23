//! 将 app.ico 作为 Win32 图标资源嵌入可执行文件。
//!
//! 优先使用环境变量 `WINDRES` 或 PATH 中的 windres；找不到时跳过嵌入，
//! 程序会在运行时回退到系统默认图标（保证任何环境都能编译通过）。

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn find_windres() -> Option<PathBuf> {
    if let Ok(p) = env::var("WINDRES") {
        let p = PathBuf::from(p);
        if p.exists() {
            return Some(p);
        }
    }
    for name in ["windres", "x86_64-w64-mingw32-windres"] {
        let out = Command::new("where").arg(name).output().ok();
        if let Some(out) = out {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout);
                if let Some(line) = s.lines().next() {
                    let p = PathBuf::from(line.trim());
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=resources/app.rc");
    println!("cargo:rerun-if-changed=resources/app.ico");
    println!("cargo:rerun-if-env-changed=WINDRES");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let windres = match find_windres() {
        Some(w) => w,
        None => {
            println!("cargo:warning=未找到 windres，跳过图标嵌入（将使用系统默认图标）");
            return;
        }
    };

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let obj = out.join("app_resource.o");

    // 用 workspace 版本生成 VERSIONINFO，避免.rc 里硬编码版本导致漂移。
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let mut parts = version.split('.').map(|s| s.parse::<u16>().unwrap_or(0));
    let v_major = parts.next().unwrap_or(0);
    let v_minor = parts.next().unwrap_or(0);
    let v_patch = parts.next().unwrap_or(0);
    let version_comma = format!("{v_major},{v_minor},{v_patch},0");
    let icon = PathBuf::from("resources/app.ico")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("resources/app.ico"))
        .display()
        .to_string()
        .replace('\\', "/");

    let template = match fs::read_to_string("resources/app.rc") {
        Ok(s) => s,
        Err(e) => {
            println!("cargo:warning=读取 resources/app.rc 失败，跳过资源嵌入：{e}");
            return;
        }
    };
    let rc = template
        .replace("@ICON@", &icon)
        .replace("@VERSION@", &version)
        .replace("@VERSION_COMMA@", &version_comma)
        .replace("@BASENAME@", "CoreMemoEmulator.exe");
    let rc_path = out.join("app_resource.rc");
    if fs::write(&rc_path, rc).is_err() {
        println!("cargo:warning=写入生成的.rc 失败，跳过资源嵌入");
        return;
    }

    let status = Command::new(&windres)
        .arg("-i")
        .arg(&rc_path)
        .arg("-o")
        .arg(&obj)
        .arg("-O")
        .arg("coff")
        .status()
        .expect("windres 执行失败");
    if !status.success() {
        println!("cargo:warning=windres 编译图标资源失败，跳过嵌入");
        return;
    }
    println!("cargo:rustc-link-arg={}", obj.display());
}
