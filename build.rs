//! 把 `resources.rc` 编译成 Windows 资源对象并链接进 exe（应用图标）。
//!
//! GNU 工具链下用 `windres`；如果找不到 windres，就不链接图标资源（程序照常可编译，
//! 只是 exe 在资源管理器里显示默认图标），不会让构建失败。

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=resources.rc");
    println!("cargo:rerun-if-changed=assets/app.ico");

    // 目标不是 Windows（交叉编译场景）就跳过。
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let obj = out_dir.join("resources.o");
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"));
    let rc = manifest_dir.join("resources.rc");

    // 尝试候选 windres：环境变量 WINDIRES → PATH 上的 windres → MinGW 常见位置。
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(w) = env::var("WINDRES") {
        candidates.push(PathBuf::from(w));
    }
    candidates.push(PathBuf::from("windres"));
    if let Ok(p) = env::var("MINGW_BIN") {
        candidates.push(PathBuf::from(p).join("windres.exe"));
    }
    for base in [
        r"E:\mingw\mingw64\bin\windres.exe",
        r"C:\msys64\mingw64\bin\windres.exe",
        r"C:\Program Files\LLVM\bin\llvm-windres.exe",
    ] {
        candidates.push(PathBuf::from(base));
    }

    for windres in &candidates {
        let status = Command::new(windres)
            .arg("-i")
            .arg(&rc)
            .arg("-O")
            .arg("coff")
            .arg("-o")
            .arg(&obj)
            .status();
        if let Ok(s) = status {
            if s.success() {
                // 把对象文件交给链接器
                println!("cargo:rustc-link-arg={}", obj.display());
                return;
            }
        }
    }

    println!("cargo:warning=windres 未找到或执行失败：exe 将不带自定义图标（程序仍可运行）");
}
