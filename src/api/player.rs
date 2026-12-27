//! Optional player lookups. No request runs in the background until the
//! player selects one of these controls. Only public results are cached.
use super::Api;
use crate::{
    batch::Catalog,
    lazer::Location,
    network::Service,
    profile::{self, MODES, Play},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::{HashMap, HashSet};

pub type Popular = HashMap<u32, u64>;
pub type Passed = HashSet<u32>;

/// 用类型区分可由用户补齐的条件，避免界面依赖错误文案跳转。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Setup {
    Source,
    Player,
    Official,
}

impl std::fmt::Display for Setup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Source => "此项需要官网数据，请将成绩来源改为「合并」或「官网」",
            Self::Player => "未识别到玩家，请填写用户名或 ID",
            Self::Official => "请先配置 osu! 官网连接",
        })
    }
}

impl std::error::Error for Setup {}

#[derive(Serialize, Deserialize)]
struct Saved<T> {
    user_id: u32,
    updated: chrono::DateTime<chrono::Utc>,
    data: T,
}

pub struct ResultSet<T> {
    pub data: T,
    pub notice: Option<String>,
}

pub struct Player {
    pub api: Api,
    pub name: String,
    pub id: Option<u32>,
    pub location: Location,
    pub local_only: bool,
    pub cache: std::path::PathBuf,
}

impl Player {
    fn read<T: Serialize + DeserializeOwned>(
        &self,
        kind: &str,
        key: u32,
        load: impl Fn(&mut Catalog, u32) -> Result<T>,
    ) -> Result<ResultSet<T>> {
        ensure!(!self.local_only, Setup::Source);
        let name = if self.name.is_empty() {
            profile::detect(&self.location).name
        } else {
            self.name.clone()
        };
        ensure!(profile::valid_user(&name), Setup::Player);
        let path = self
            .cache
            .join(format!("{kind}-{}-{key}.json", name.to_ascii_lowercase()));
        let known_id = self.id.or_else(|| name.parse().ok()).filter(|n| *n > 0);
        let routes = self.api.routes();
        let fetch = routes.try_sources(&[Service::Official], |_| {
            let catalog = routes.catalog().context(Setup::Official)?;
            let mut api = catalog.lock().unwrap();
            let id = match known_id {
                Some(id) => id,
                None => {
                    #[derive(Deserialize)]
                    struct Account {
                        id: u32,
                    }
                    api.get::<Account>(&format!("users/{name}"), &[("key", "username")])?
                        .id
                }
            };
            load(&mut api, id).map(|data| (id, data))
        });
        match fetch {
            Ok((user_id, data)) => {
                let saved = Saved {
                    user_id,
                    updated: chrono::Utc::now(),
                    data,
                };
                if let Ok(bytes) = serde_json::to_vec(&saved) {
                    let _ = profile::store(&path, &bytes);
                }
                Ok(ResultSet {
                    data: saved.data,
                    notice: None,
                })
            }
            Err(e) => {
                let cached = crate::network::cached_json::<Saved<T>>(path)
                    .filter(|cached| known_id.is_none_or(|id| id == cached.user_id))
                    .ok_or(e)?;
                let when = cached
                    .updated
                    .with_timezone(&chrono::Local)
                    .format("%m-%d %H:%M");
                Ok(ResultSet {
                    data: cached.data,
                    notice: Some(format!("官网暂不可用，显示 {when} 的缓存")),
                })
            }
        }
    }
    pub fn best(&self, mode: u8) -> Result<ResultSet<Vec<Play>>> {
        self.read("best", u32::from(mode), |api, id| best(api, id, mode))
    }
    pub fn popular(&self) -> Result<ResultSet<Popular>> {
        self.read("popular", 0, popular)
    }
    pub fn passed(&self, sid: u32) -> Result<ResultSet<Passed>> {
        self.read("passed", sid, |api, id| passed(api, id, sid))
    }
}

fn best(api: &mut Catalog, id: u32, mode: u8) -> Result<Vec<Play>> {
    let ruleset = MODES.get(mode as usize).context("无效游戏模式")?;
    let mut plays: Vec<Play> = api.get(
        &format!("users/{id}/scores/best"),
        &[("mode", ruleset), ("limit", "100"), ("legacy_only", "0")],
    )?;
    ensure!(
        plays.iter().all(|p| p.user_id == id
            && p.ruleset_id == mode
            && p.beatmap.id > 0
            && p.passed
            && p.pp.is_some_and(|v| v.is_finite() && v >= 0.)),
        "官网返回的最佳成绩不完整"
    );
    plays.truncate(100);
    Ok(plays)
}

#[derive(Deserialize)]
struct Played {
    count: u64,
    beatmapset: Option<SetId>,
    beatmap: Option<Beatmap>,
}
#[derive(Deserialize)]
struct SetId {
    id: u32,
}
#[derive(Deserialize)]
struct Beatmap {
    id: u32,
    beatmapset_id: u32,
}

fn aggregate(rows: Vec<Played>) -> Popular {
    let mut counts = Popular::new();
    for row in rows {
        if let Some(sid) = row
            .beatmapset
            .map(|s| s.id)
            .or_else(|| row.beatmap.map(|b| b.beatmapset_id))
            && sid > 0
            && row.count > 0
        {
            let n = counts.entry(sid).or_default();
            *n = n.saturating_add(row.count);
        }
    }
    counts
}
fn popular(api: &mut Catalog, id: u32) -> Result<Popular> {
    let plays = api.get(
        &format!("users/{id}/beatmapsets/most_played"),
        &[("limit", "100")],
    )?;
    Ok(aggregate(plays))
}

fn passed(api: &mut Catalog, id: u32, sid: u32) -> Result<Passed> {
    #[derive(Deserialize)]
    struct Response {
        beatmaps_passed: Vec<Beatmap>,
    }
    let result: Response = api.get(
        &format!("users/{id}/beatmaps-passed"),
        &[
            ("beatmapset_ids[]", &sid.to_string()),
            ("exclude_converts", "true"),
            ("no_diff_reduction", "false"),
        ],
    )?;
    Ok(result
        .beatmaps_passed
        .into_iter()
        .filter(|m| m.beatmapset_id == sid)
        .map(|m| m.id)
        .collect())
}

// Estimate only the weighted change of the returned BP list. A replacement
// can move up the list and reduce the weight of every score it overtakes.
pub fn gain(plays: &[Play], selected: usize, fc: f64) -> Option<(usize, f64)> {
    let old = plays.get(selected)?.pp?;
    if !fc.is_finite() || fc <= old {
        return None;
    }
    // Scores outside the changed rank range have identical weights.
    let rank = plays[..selected].partition_point(|p| p.pp.is_some_and(|v| v >= fc));
    let mut weight = 0.95f64.powi(rank as i32);
    let mut previous = fc;
    let mut delta = 0.;
    for play in &plays[rank..=selected] {
        let value = play.pp?;
        delta += (previous - value) * weight;
        previous = value;
        weight *= 0.95;
    }
    Some((rank + 1, delta.max(0.)))
}

#[cfg(test)]
pub(super) fn live(api: &mut Catalog) -> Result<()> {
    // Public data only. Use a stable public ID, independent of the local account.
    let user = 124493;
    let scores = best(api, user, 0)?;
    let sid = scores
        .first()
        .context("missing best score")?
        .beatmap
        .beatmapset_id;
    let cleared = passed(api, user, sid)?;
    let songs = popular(api, user)?;
    println!(
        "{} best scores, {} clear(s) on one set, {} unique popular sets",
        scores.len(),
        cleared.len(),
        songs.len()
    );
    ensure!(
        cleared.contains(&scores[0].beatmap.id) && !songs.is_empty(),
        "unexpected player response"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_results_are_isolated_by_account_set_and_source() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut player = Player {
            api: Api::new()?,
            name: "Test Player".into(),
            id: Some(42),
            location: Default::default(),
            local_only: false,
            cache: dir.path().to_path_buf(),
        };
        let sample = Saved {
            user_id: 42,
            updated: chrono::Utc::now(),
            data: Passed::from([73]),
        };
        profile::store(
            &dir.path().join("passed-test player-12.json"),
            &serde_json::to_vec(&sample)?,
        )?;
        let result = player.passed(12)?;
        assert!(result.notice.is_some());
        assert_eq!(result.data, sample.data);
        let reason = |p: &Player, id| p.passed(id).err().unwrap().downcast::<Setup>().unwrap();
        assert_eq!(reason(&player, 13), Setup::Official);
        player.id = Some(43);
        assert!(player.passed(12).is_err());
        player.id = Some(42);
        player.local_only = true;
        assert_eq!(reason(&player, 12), Setup::Source);
        player.local_only = false;
        player.name = "invalid?".into();
        assert_eq!(reason(&player, 12), Setup::Player);
        Ok(())
    }

    #[test]
    fn merges_popular_difficulties_by_set() {
        let rows=serde_json::from_str(r#"[{"count":12,"beatmapset":{"id":8}},{"count":3,"beatmap":{"id":91,"beatmapset_id":8}},{"count":6,"beatmapset":null}]"#).unwrap();
        assert_eq!(aggregate(rows), Popular::from([(8, 15)]));
    }
    #[test]
    fn gain_accounts_for_overtaken_scores() {
        let plays = [300., 200., 100.].map(|pp| Play {
            pp: Some(pp),
            ..Default::default()
        });
        let (rank, delta) = gain(&plays, 2, 250.).unwrap();
        assert_eq!(rank, 2);
        assert!((delta - (50. * 0.95 + 100. * 0.95 * 0.95)).abs() < 0.00001);
        assert_eq!(gain(&plays, 0, 280.), None);
    }
}
