//! osu! API v2. Client credentials are used only for the public OAuth grant.
use super::{Options, check, sleep_checked};
use crate::network::Settings;
use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
use reqwest::{StatusCode, blocking::Client, header};
use serde::Deserialize;
use std::{
    fs,
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(crate) struct Credentials {
    pub id: u64,
    pub secret: String,
}

impl Credentials {
    pub fn new(id: &str, secret: &str) -> Result<Self> {
        let id = id
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|i| *i > 0)
            .context("Client ID 应为正整数")?;
        let secret = secret.trim();
        ensure!(
            !secret.is_empty()
                && secret.len() <= 512
                && secret.bytes().all(|b| b.is_ascii_graphic()),
            "请填写有效的 Client Secret"
        );
        Ok(Self {
            id,
            secret: secret.into(),
        })
    }
    pub fn from_vault((id, bytes): (String, Vec<u8>)) -> Option<Self> {
        Self::new(&id, std::str::from_utf8(&bytes).ok()?).ok()
    }
    pub(super) fn from_file(path: &Path) -> Result<Self> {
        let json = fs::read_to_string(path).context("无法读取 API 配置文件")?;
        let config: serde_json::Value = serde_json::from_str(json.trim_start_matches('\u{feff}'))
            .map_err(|_| anyhow::anyhow!("无法解析 API 配置文件"))?;
        let id = config
            .get("client_id")
            .or_else(|| config.get("clientId"))
            .context("需要 API v2 的 client_id 和 client_secret，旧版 API Key 无法使用")?;
        let secret = config
            .get("client_secret")
            .or_else(|| config.get("clientSecret"))
            .and_then(|s| s.as_str())
            .context("配置缺少 client_secret")?;
        Self::new(id.as_str().unwrap_or(&id.to_string()), secret)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };

    #[test]
    fn accepts_oauth_configs_and_rejects_legacy_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("download_config.json");
        for config in [
            r#"{"client_id":5,"client_secret":"test!"}"#,
            r#"{"clientId":"5","clientSecret":"test!"}"#,
        ] {
            fs::write(&path, config).unwrap();
            let c = Credentials::from_file(&path).unwrap();
            assert_eq!(c.id, 5);
            assert_eq!(c.secret, "test!");
        }
        fs::write(&path, r#"{"api_key":"legacy-key"}"#).unwrap();
        assert!(Credentials::from_file(&path).is_err());
    }

    #[test]
    fn authenticates_refreshes_and_passes_opaque_cursor() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut api = Catalog::open(&Options {
            vault: true,
            supplied: Some(Credentials::new("14", "test-secret").unwrap()),
            ..Default::default()
        })
        .unwrap();
        api.base = format!("http://{}", server.local_addr().unwrap());
        api.client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        let worker = std::thread::spawn(move || {
            for i in 0..5 {
                let (mut socket, _) = server.accept().unwrap();
                let mut reader = BufReader::new(&mut socket);
                let mut request = String::new();
                while !request.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut request).unwrap() > 0);
                }
                let (status, body) = if i == 0 || i == 2 {
                    assert!(request.starts_with("POST /oauth/token "));
                    let size = request
                        .to_lowercase()
                        .lines()
                        .find_map(|l| {
                            l.strip_prefix("content-length: ")
                                .and_then(|v| v.parse::<usize>().ok())
                        })
                        .unwrap();
                    let mut payload = vec![0; size];
                    reader.read_exact(&mut payload).unwrap();
                    assert_eq!(&payload,b"client_id=14&client_secret=test-secret&grant_type=client_credentials&scope=public");
                    (
                        "200 OK",
                        format!(r#"{{"access_token":"token-{i}","expires_in":3600}}"#),
                    )
                } else {
                    assert!(request.starts_with("GET /api/v2/beatmapsets/search?m=2&"));
                    assert!(!request.contains("test-secret"));
                    assert!(request.to_lowercase().contains(if i == 1 {
                        "authorization: bearer token-0"
                    } else {
                        "authorization: bearer token-2"
                    }));
                    if i == 1 {
                        ("401 Unauthorized", "{}".into())
                    } else if i == 3 {
                        assert!(
                            request.contains("s=leaderboard")
                                && request.contains("q=ranked%3E%3D2024-02-29")
                        );
                        ("200 OK",r#"{"beatmapsets":[{"id":9,"ranked":4,"ranked_date":"2024-02-29T08:00:00+08:00","beatmaps":[{"mode_int":2}],"artist":"a","creator":"c","title":"t"}],"cursor_string":"a+/="}"#.into())
                    } else {
                        assert!(
                            request.contains("s=qualified")
                                && !request.contains("&q=")
                                && request.contains("cursor_string=a%2B%2F%3D")
                        );
                        (
                            "200 OK",
                            r#"{"beatmapsets":[],"cursor_string":null}"#.into(),
                        )
                    }
                };
                write!(socket,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            }
        });
        let stop = AtomicBool::new(false);
        let start = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        let page = api
            .page(2, start, Filter::Leaderboard, None, &stop)
            .unwrap();
        assert_eq!(page.beatmapsets[0].ranked_date.unwrap().date_naive(), start);
        api.page(
            2,
            start,
            Filter::Qualified,
            page.cursor_string.as_deref(),
            &stop,
        )
        .unwrap();
        worker.join().unwrap();
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Filter {
    Leaderboard,
    Ranked,
    Qualified,
}

impl Filter {
    fn name(self) -> &'static str {
        match self {
            Self::Leaderboard => "leaderboard",
            Self::Ranked => "ranked",
            Self::Qualified => "qualified",
        }
    }
    pub(super) fn includes(self, status: i32) -> bool {
        match self {
            Self::Leaderboard => matches!(status, 1 | 2 | 4),
            Self::Ranked => matches!(status, 1 | 2),
            Self::Qualified => status == 3,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Difficulty {
    pub mode_int: u8,
    #[serde(default)]
    pub convert: bool,
}
#[derive(Deserialize)]
pub(super) struct MapRow {
    pub id: u32,
    pub ranked: i32,
    pub ranked_date: Option<chrono::DateTime<chrono::Utc>>,
    pub beatmaps: Vec<Difficulty>,
    pub title: String,
    pub artist: String,
    pub creator: String,
}
#[derive(Deserialize)]
pub(super) struct Page {
    pub beatmapsets: Vec<MapRow>,
    pub cursor_string: Option<String>,
    pub error: Option<String>,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    expires_in: u64,
}
pub(crate) struct Catalog {
    retries: u8,
    client: Client,
    credentials: Credentials,
    token: Option<(String, Instant)>,
    base: String,
}
fn check_limit(response: &reqwest::blocking::Response) -> Result<()> {
    if response.status() == StatusCode::TOO_MANY_REQUESTS {
        let seconds = response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(60);
        return Err(super::RateLimited(seconds).into());
    }
    Ok(())
}

impl Catalog {
    #[cfg(test)]
    pub(super) fn open(options: &Options) -> Result<Self> {
        Self::with_settings(options, &Settings::default())
    }
    pub(crate) fn with_settings(options: &Options, settings: &Settings) -> Result<Self> {
        let credentials = if options.vault {
            options
                .supplied
                .clone()
                .context("无法读取 v2 凭据，请在设置中重新保存")?
        } else {
            Credentials::from_file(&options.config_path().context("请先配置 osu! API v2")?)?
        };
        Ok(Self {
            credentials,
            token: None,
            base: "https://osu.ppy.sh".into(),
            client: settings.client(true)?,
            retries: settings.retries,
        })
    }
    fn bearer(&mut self) -> Result<&str> {
        if self
            .token
            .as_ref()
            .is_none_or(|(_, until)| Instant::now() >= *until)
        {
            let response = self
                .client
                .post(format!("{}/oauth/token", self.base))
                .header(header::ACCEPT, "application/json")
                .form(&[
                    ("client_id", self.credentials.id.to_string().as_str()),
                    ("client_secret", self.credentials.secret.as_str()),
                    ("grant_type", "client_credentials"),
                    ("scope", "public"),
                ])
                .send()
                .map_err(|e| e.without_url())
                .context("无法连接 osu! OAuth 服务")?;
            check_limit(&response)?;
            if response.status().is_server_error() {
                return Err(response
                    .error_for_status()
                    .unwrap_err()
                    .without_url()
                    .into());
            }
            ensure!(
                response.status().is_success(),
                "OAuth 授权失败（HTTP {}），请检查 Client ID 和 Client Secret",
                response.status().as_u16()
            );
            let token = crate::network::read_json::<Token>(response)
                .map_err(|_| anyhow::anyhow!("官网未返回有效的访问令牌"))?;
            ensure!(
                !token.access_token.is_empty() && token.expires_in > 0,
                "官网未返回有效的访问令牌"
            );
            let until = Instant::now()
                + Duration::from_secs(token.expires_in.min(86400).saturating_sub(30));
            self.token = Some((token.access_token, until));
        }
        Ok(&self.token.as_ref().unwrap().0)
    }

    pub(crate) fn get<T: serde::de::DeserializeOwned>(
        &mut self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T> {
        for refresh in [false, true] {
            let request = self
                .client
                .get(format!("{}/api/v2/{path}", self.base))
                .header(header::ACCEPT, "application/json")
                .header("x-api-version", "20220705")
                .query(query);
            let response = request
                .bearer_auth(self.bearer()?)
                .send()
                .map_err(|e| e.without_url())?;
            if response.status() == StatusCode::UNAUTHORIZED && !refresh {
                self.token = None;
                continue;
            }
            check_limit(&response)?;
            let response = response.error_for_status().map_err(|e| e.without_url())?;
            ensure!(response.status().is_success(), "官网未返回有效响应");
            return crate::network::read_json(response).context("官网未返回有效的 v2 数据");
        }
        unreachable!()
    }

    pub(super) fn page(
        &mut self,
        mode: u8,
        start: NaiveDate,
        filter: Filter,
        cursor: Option<&str>,
        stop: &AtomicBool,
    ) -> Result<Page> {
        let mode = mode.to_string();
        let since = format!("ranked>={start}");
        let mut query = vec![
            ("m", mode.as_str()),
            ("s", filter.name()),
            ("sort", "ranked_asc"),
            ("nsfw", "true"),
        ];
        // Qualified ordering is unrelated to approval date. Read every cursor.
        if filter != Filter::Qualified {
            query.push(("q", &since));
        }
        if let Some(cursor) = cursor {
            query.push(("cursor_string", cursor));
        }
        for attempt in 0..=self.retries {
            check(stop)?;
            match self.get::<Page>("beatmapsets/search", &query) {
                Ok(page) => {
                    ensure!(
                        page.error.as_deref().is_none_or(str::is_empty),
                        "官网谱面搜索暂不可用，请稍后重试"
                    );
                    return Ok(page);
                }
                Err(e) if attempt < self.retries && crate::network::transient(&e) => {
                    sleep_checked(stop, Duration::from_secs(1 << attempt))?;
                }
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    }
}
