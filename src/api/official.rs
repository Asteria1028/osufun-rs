use super::{Detail, Difficulty, Page, Query, Set};
use crate::batch::Catalog;
use anyhow::{Result, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
struct Chart {
    id: u32,
    mode_int: u8,
    #[serde(default)]
    convert: bool,
    version: String,
    difficulty_rating: f32,
    total_length: u32,
    max_combo: Option<u32>,
    #[serde(default)]
    count_circles: u32,
    #[serde(default)]
    count_sliders: u32,
    #[serde(default)]
    count_spinners: u32,
    #[serde(default)]
    cs: f32,
    #[serde(default)]
    ar: f32,
    #[serde(default)]
    accuracy: f32,
    #[serde(default)]
    drain: f32,
}

#[derive(Deserialize)]
struct Row {
    id: u32,
    title: String,
    artist: String,
    creator: String,
    ranked: i32,
    favourite_count: u64,
    play_count: u64,
    last_updated: Option<chrono::DateTime<chrono::Utc>>,
    source: Option<String>,
    bpm: Option<f32>,
    beatmaps: Vec<Chart>,
}

impl Row {
    fn set(&self) -> Set {
        let modes = self
            .beatmaps
            .iter()
            .filter(|b| b.mode_int < 4 && !b.convert)
            .fold(0, |mask, b| mask | (1 << b.mode_int));
        Set {
            sid: self.id,
            title: self.title.clone(),
            artist: self.artist.clone(),
            creator: self.creator.clone(),
            approved: self.ranked,
            modes,
            favourite_count: self.favourite_count,
            play_count: self.play_count,
            lastupdate: self
                .last_updated
                .map(|t| t.timestamp().max(0) as u64)
                .unwrap_or_default(),
        }
    }
    fn detail(self) -> Detail {
        Detail {
            set: self.set(),
            bpm: self.bpm.unwrap_or_default(),
            source: self.source.unwrap_or_default(),
            bid_data: self
                .beatmaps
                .into_iter()
                .filter(|b| !b.convert)
                .map(|b| Difficulty {
                    bid: b.id,
                    mode: b.mode_int,
                    version: b.version,
                    star: b.difficulty_rating,
                    length: b.total_length,
                    maxcombo: b.max_combo.unwrap_or_default(),
                    circles: b.count_circles,
                    sliders: b.count_sliders,
                    spinners: b.count_spinners,
                    cs: b.cs,
                    ar: b.ar,
                    od: b.accuracy,
                    hp: b.drain,
                })
                .collect(),
        }
    }
}

pub fn detail(api: &mut Catalog, sid: u32) -> Result<Detail> {
    Ok(api.get::<Row>(&format!("beatmapsets/{sid}"), &[])?.detail())
}

pub fn search(api: &mut Catalog, query: &Query) -> Result<Page> {
    #[derive(Deserialize)]
    struct Response {
        beatmapsets: Vec<Row>,
        cursor_string: Option<String>,
        error: Option<String>,
    }
    let sort = if !query.text.is_empty() {
        "relevance_desc"
    } else if query.newest {
        "ranked_desc"
    } else {
        "plays_desc"
    };
    let mut params = vec![
        ("sort", sort),
        (
            "s",
            if query.text.is_empty() {
                "leaderboard"
            } else {
                "any"
            },
        ),
        ("nsfw", "true"),
    ];
    let mode = query.mode.map(|m| m.to_string());
    if let Some(m) = mode.as_deref() {
        params.push(("m", m));
    }
    if !query.text.is_empty() {
        params.push(("q", query.text.as_str()));
    }
    if let Some(c) = query.cursor.official.as_deref() {
        params.push(("cursor_string", c));
    }
    let page: Response = api.get("beatmapsets/search", &params)?;
    ensure!(
        page.error.as_deref().is_none_or(str::is_empty),
        "官网谱面搜索暂不可用"
    );
    let next = page.cursor_string.filter(|c| !c.is_empty());
    ensure!(
        next.is_none() || next != query.cursor.official,
        "官网分页游标重复"
    );
    let mut cursor = query.cursor.clone();
    cursor.official = next;
    Ok(Page {
        data: page
            .beatmapsets
            .iter()
            .map(Row::set)
            .filter(|m| query.mode.is_none_or(|mode| m.modes & (1 << mode) != 0))
            .collect(),
        endid: u64::from(cursor.official.is_some()),
        cursor,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Uses the configured osuFun API v2 account for read-only official search and detail checks"]
    fn live_official_source() -> Result<()> {
        use gpui_kit::*;
        let mut options = crate::download::Library::load()?.catalog;
        if options.vault {
            let (sender, receiver) = std::sync::mpsc::channel();
            application().run(move |cx| {
                let task = cx.read_credentials(crate::batch::KEY_TARGET);
                cx.spawn(async move |cx| {
                    let creds = task
                        .await
                        .ok()
                        .flatten()
                        .and_then(crate::batch::Credentials::from_vault);
                    let _ = sender.send(creds);
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
            options.supplied = receiver.recv()?;
        }
        let mut api = Catalog::with_settings(&options, &Default::default())?;
        let page = search(&mut api, &Query::default())?;
        ensure!(
            !page.data.is_empty() && page.cursor.official.is_some(),
            "no official page"
        );
        let sid = page.data[0].sid;
        let info = detail(&mut api, sid)?;
        ensure!(
            info.set.sid == sid && !info.bid_data.is_empty(),
            "no official difficulties"
        );
        let next = search(
            &mut api,
            &Query {
                cursor: page.cursor,
                ..Default::default()
            },
        )?;
        ensure!(
            !next.data.is_empty() && next.data[0].sid != sid,
            "no next official page"
        );
        let latest = search(
            &mut api,
            &Query {
                newest: true,
                mode: Some(3),
                ..Default::default()
            },
        )?;
        ensure!(
            !latest.data.is_empty() && latest.data.iter().all(|m| m.modes & 8 != 0),
            "mode mismatch"
        );
        let keyword = search(
            &mut api,
            &Query {
                text: "quaver".into(),
                ..Default::default()
            },
        )?;
        ensure!(!keyword.data.is_empty(), "empty search");
        crate::api::player::live(&mut api)?;
        crate::batch::live_resume(&mut api)
    }

    #[test]
    fn converts_only_native_difficulties() {
        let row:Row=serde_json::from_str(r#"{"id":9,"artist":"A","title":"T","creator":"C","ranked":1,
           "favourite_count":5,"play_count":100,"bpm":181.5,"last_updated":"2025-01-01T00:00:00Z",
           "beatmaps":[{"id":1,"mode_int":0,"version":"Insane","difficulty_rating":4.3,
           "total_length":104,"accuracy":8.5,"drain":6.0,"count_sliders":15},
           {"id":2,"mode_int":3,"version":"Convert","difficulty_rating":3.4,"total_length":102,"convert":true}]}"#).unwrap();
        let d = row.detail();
        assert_eq!(
            (d.set.sid, d.set.modes, d.set.lastupdate),
            (9, 1, 1735689600)
        );
        assert_eq!(
            (d.bid_data.len(), d.bid_data[0].od, d.bid_data[0].sliders),
            (1, 8.5, 15)
        );
    }
}
