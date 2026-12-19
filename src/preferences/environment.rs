use crate::{lazer::Location, profile};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Default)]
pub struct Environment {
    pub client: bool,
    pub version: Option<String>,
    pub runtime: Option<String>,
    pub rules: bool,
    pub player: String,
}

pub fn default_client() -> Option<PathBuf> {
    let parent = dirs::data_local_dir()?.join("osulazer");
    [parent.join("osu!.exe"), parent.join("current/osu!.exe")]
        .into_iter()
        .find(|p| p.is_file())
}

pub fn rules_root(exe: &Path) -> Option<PathBuf> {
    if !exe.is_absolute() || !exe.is_file() || !exe.file_name()?.eq_ignore_ascii_case("osu!.exe") {
        return None;
    }
    let parent = exe.parent()?;
    [parent.join("current"), parent.to_owned()]
        .into_iter()
        .find(|p| p.join("osu!.exe").is_file() && p.join("osu.Game.dll").is_file())
}

fn runtime(base: &Path) -> Option<String> {
    if !base.join("dotnet.exe").is_file() {
        return None;
    }
    let patch = fs::read_dir(base.join("shared/Microsoft.NETCore.App"))
        .ok()?
        .flatten()
        .filter_map(|f| {
            let version = f
                .file_name()
                .to_str()?
                .strip_prefix("10.0.")?
                .parse::<u32>()
                .ok()?;
            f.path().join("coreclr.dll").is_file().then_some(version)
        })
        .max()?;
    Some(format!("10.0.{patch}"))
}

impl Environment {
    pub fn detect(loc: &Location) -> Self {
        let client = loc.exe.as_ref().is_some_and(|p| {
            p.is_file()
                && p.file_name()
                    .is_some_and(|f| f.eq_ignore_ascii_case("osu!.exe"))
        });
        let root = loc.exe.as_deref().and_then(rules_root);
        #[cfg(windows)]
        let version = root
            .as_ref()
            .and_then(|p| super::windows::file_version(&p.join("osu.Game.dll")));
        #[cfg(not(windows))]
        let version = None;
        let runtime = std::env::var_os("ProgramFiles")
            .and_then(|dir| runtime(&PathBuf::from(dir).join("dotnet")));
        let rules = cfg!(lazer_calculator)
            && root.as_ref().is_some_and(|dir| {
                [
                    "osu.Framework",
                    "osu.Game.Rulesets.Osu",
                    "osu.Game.Rulesets.Taiko",
                    "osu.Game.Rulesets.Catch",
                    "osu.Game.Rulesets.Mania",
                    "Realm",
                    "Newtonsoft.Json",
                ]
                .iter()
                .all(|name| dir.join(format!("{name}.dll")).is_file())
            });
        Self {
            client,
            version,
            runtime,
            rules,
            player: profile::detect(loc).name,
        }
    }
    pub fn ready(&self) -> bool {
        self.rules && self.runtime.is_some()
    }
}
