#[cfg(target_os = "linux")]
#[path = "src/platform/linux/appimage.rs"]
mod appimage;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(lazer_calculator)");
    println!("cargo:rustc-check-cfg=cfg(lazer_library)");
    #[cfg(windows)]
    {
        #[cfg(target_env = "msvc")]
        println!("cargo:rustc-link-arg-bin=osufun=/PDBALTPATH:%_PDB%");
        println!("cargo:rerun-if-changed=assets/app.rc");
        println!("cargo:rerun-if-changed=assets/osufun.ico");
        embed_resource::compile("assets/app.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("compile the osu!fun Windows icon");
    }
    #[cfg(any(windows, target_os = "linux"))]
    if std::env::var("HOST") == std::env::var("TARGET") {
        let root = installed_rules();
        #[cfg(target_os = "linux")]
        let mut root = root;
        #[cfg(target_os = "linux")]
        let _files = {
            println!("cargo:rerun-if-changed=src/platform/linux/appimage.rs");
            println!("cargo:rerun-if-env-changed=OSUFUN_LAZER_APPIMAGE");
            println!("cargo:rerun-if-env-changed=HOME");
            println!("cargo:rerun-if-env-changed=XDG_DATA_HOME");
            let image = std::env::var_os("OSUFUN_LAZER_APPIMAGE")
                .map(std::path::PathBuf::from)
                .or_else(|| {
                    Some(
                        std::path::PathBuf::from(std::env::var_os("HOME")?)
                            .join("Applications/osu.AppImage"),
                    )
                });
            if root.is_none()
                && let Some(image) = image.filter(|p| p.is_file())
            {
                println!("cargo:rerun-if-changed={}", image.display());
                appimage::unpack(&image).map(|(dir, files)| {
                    root = Some(dir);
                    files
                })
            } else {
                None
            }
        };
        println!("cargo:rerun-if-env-changed=OSUFUN_REQUIRE_ADAPTERS");
        let required = std::env::var_os("OSUFUN_REQUIRE_ADAPTERS").is_some();
        println!("cargo:rerun-if-changed=tools/LazerPerformance/ReplayScore.cs");
        println!("cargo:rerun-if-changed=tools/LazerPerformance/ManiaReplayScore.cs");
        println!("cargo:rerun-if-changed=tools/LazerPerformance/OtherReplayScore.cs");
        if !build_adapter("LazerLibrary", "lazer_library", root.as_deref()) {
            assert!(!required, "Release requires the lazer library adapter");
            println!(
                "cargo:warning=Building without lazer library management (osu!lazer and .NET 10 SDK required)"
            );
        }
        if !build_adapter("LazerPerformance", "lazer_calculator", root.as_deref()) {
            assert!(!required, "Release requires the official ruleset adapter");
            println!(
                "cargo:warning=Building with Rust PP only (osu!lazer and .NET 10 SDK required for official calculator)"
            );
        }
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn installed_rules() -> Option<std::path::PathBuf> {
    use std::{env, path::PathBuf};
    println!("cargo:rerun-if-env-changed=OSUFUN_LAZER_ROOT");
    let root = env::var_os("OSUFUN_LAZER_ROOT")
        .map(PathBuf::from)
        .or_else(|| {
            #[cfg(windows)]
            {
                Some(PathBuf::from(env::var_os("LOCALAPPDATA")?).join("osulazer/current"))
            }
            #[cfg(target_os = "linux")]
            {
                let data = env::var_os("XDG_DATA_HOME")
                    .map(PathBuf::from)
                    .or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".local/share")))?;
                let path = "flatpak/app/sh.ppy.osu/current/active/files/bin";
                [
                    data.join(path),
                    PathBuf::from("/var/lib").join(path),
                    data.join("osulazer/current"),
                ]
                .into_iter()
                .find(|p| p.join("osu.Game.dll").is_file())
            }
        });
    let root = root.and_then(|p| std::path::absolute(p).ok())?;
    let rules = root.join("osu.Game.dll");
    if !rules.is_file() {
        return None;
    }
    println!("cargo:rerun-if-changed={}", rules.display());
    Some(root)
}

#[cfg(any(windows, target_os = "linux"))]
fn build_adapter(project: &str, flag: &str, root: Option<&std::path::Path>) -> bool {
    use std::{env, path::PathBuf, process::Command};
    println!("cargo:rerun-if-changed=tools/{project}/Program.cs");
    println!("cargo:rerun-if-changed=tools/{project}/{project}.csproj");
    let Some(root) = root else {
        return false;
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let result = Command::new("dotnet")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .args([
            "build",
            &format!("tools/{project}/{project}.csproj"),
            "--nologo",
            "-c",
            "Release",
            "--artifacts-path",
        ])
        .arg(out.join("dotnet").join(project))
        .arg(format!("-p:LazerRoot={}", root.display()))
        .arg("-o")
        .arg(&out)
        .output();
    if let Ok(r) = &result
        && !r.status.success()
    {
        for error in String::from_utf8_lossy(&r.stdout)
            .lines()
            .filter(|s| s.contains(": error"))
            .take(3)
        {
            println!("cargo:warning={error}");
        }
    }
    if result.is_ok_and(|r| r.status.success()) && out.join(format!("{project}.dll")).is_file() {
        println!("cargo:rustc-cfg={flag}");
        return true;
    }
    false
}
