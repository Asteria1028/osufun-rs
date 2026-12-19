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
        if !build_adapter("LazerLibrary", "lazer_library") {
            println!(
                "cargo:warning=Building without lazer library management (osu!lazer and .NET 10 SDK required)"
            );
        }
        if !build_adapter("LazerPerformance", "lazer_calculator") {
            println!(
                "cargo:warning=Building with Rust PP only (osu!lazer and .NET 10 SDK required for official calculator)"
            );
        }
    }
}

#[cfg(windows)]
fn build_adapter(project: &str, flag: &str) -> bool {
    use std::{env, path::PathBuf, process::Command};
    println!("cargo:rerun-if-env-changed=OSUFUN_LAZER_ROOT");
    println!("cargo:rerun-if-changed=tools/{project}/Program.cs");
    println!("cargo:rerun-if-changed=tools/{project}/{project}.csproj");
    let root = env::var_os("OSUFUN_LAZER_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default()).join("osulazer/current")
        });
    let rules = root.join("osu.Game.dll");
    if !rules.is_file() {
        return false;
    }
    println!("cargo:rerun-if-changed={}", rules.display());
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
    if result.is_ok_and(|r| r.status.success()) && out.join(format!("{project}.dll")).is_file() {
        println!("cargo:rustc-cfg={flag}");
        return true;
    }
    false
}
