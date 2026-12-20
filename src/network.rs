//! All workers use the same transport snapshot. Changing the proxy replaces
//! the snapshot without waiting for in-flight downloads or holding UI locks.
use crate::batch::{Catalog, Options};
use anyhow::{Context, Result, ensure};
use reqwest::{Proxy, Url, blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

// Count decoded bytes rather than trusting Content-Length on gzip responses.
// Only small metadata documents use this path, never archives or queue history.
pub fn read_json<T: serde::de::DeserializeOwned>(reader: impl Read) -> Result<T> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    let mut bytes = Vec::new();
    reader.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "元数据超过 16 MiB，已停止读取");
    Ok(serde_json::from_slice(&bytes)?)
}

pub fn cached_json<T: serde::de::DeserializeOwned>(path: impl AsRef<std::path::Path>) -> Option<T> {
    read_json(std::fs::File::open(path).ok()?).ok()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preference {
    #[default]
    Domestic,
    Auto,
    Official,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxyMode {
    #[default]
    System,
    Direct,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub preference: Preference,
    pub fallback: bool,
    pub timeout: u64,
    pub retries: u8,
    pub proxy: ProxyMode,
    pub address: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            preference: Preference::Domestic,
            fallback: true,
            timeout: 3,
            retries: 2,
            proxy: ProxyMode::System,
            address: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_oversized_json_even_without_a_content_length() {
        let mut stream = std::io::repeat(b' ').take(32 * 1024 * 1024);
        assert!(
            read_json::<serde_json::Value>(&mut stream)
                .unwrap_err()
                .to_string()
                .contains("16 MiB")
        );
        assert_eq!(stream.limit(), 16 * 1024 * 1024 - 1);
    }
    #[test]
    fn domestic_first_without_credentials_and_after_provider_failure() {
        let routes = Routes::new(&Settings::default()).unwrap();
        let order = routes.pair(Service::Sayo, Service::Official, true, None);
        let mut calls = vec![];
        let result = routes
            .try_sources(&order, |host| {
                calls.push(host);
                if host == Service::Sayo {
                    return Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into());
                }
                Ok(42)
            })
            .unwrap();
        assert_eq!(result, 42);
        assert_eq!(calls, [Service::Sayo, Service::Official]);
        routes.record(Service::Sayo, None);
        assert!(routes.cooling(Service::Sayo));
        assert!(!routes.cooling(Service::Images));
        routes
            .try_sources(&order, |host| {
                assert_eq!(host, Service::Official);
                Ok(())
            })
            .unwrap();
        routes.record(Service::Sayo, Some(Duration::from_millis(17)));
        assert!(!routes.cooling(Service::Sayo));
        let strict = Routes::new(&Settings {
            preference: Preference::Official,
            fallback: false,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(
            strict.pair(Service::Sayo, Service::Official, false, None),
            [Service::Sayo]
        );
        assert_eq!(
            strict.pair(Service::Sayo, Service::Official, true, None),
            [Service::Official]
        );
    }

    #[test]
    #[ignore = "Probes the public endpoints without credentials or downloads"]
    fn live_connections() {
        let api = Api::new().unwrap();
        let routes = api.routes();
        std::thread::scope(|scope| {
            for service in Service::ALL {
                let routes = &routes;
                scope.spawn(move || println!("{}  {}", service.label(), routes.probe(service)));
            }
        });
        assert!(
            routes.health(Service::Sayo).latency.is_some()
                || routes.health(Service::Official).latency.is_some()
        );
    }

    #[test]
    fn automatic_prefers_fast_service_but_keeps_a_live_cursor() {
        let r = Routes::new(&Settings {
            preference: Preference::Auto,
            ..Default::default()
        })
        .unwrap();
        r.record(Service::Sayo, Some(Duration::from_millis(80)));
        r.record(Service::Official, Some(Duration::from_millis(20)));
        assert_eq!(
            r.pair(Service::Sayo, Service::Official, true, None)[0],
            Service::Official
        );
        assert_eq!(
            r.pair(Service::Sayo, Service::Official, true, Some(Service::Sayo))[0],
            Service::Sayo
        );
    }

    #[test]
    fn proxy_config_is_validated_before_replacing_active_client() {
        let api = Api::new().unwrap();
        let worker = api.clone();
        let old = api.routes();
        for bad in [
            "file:///tmp/test",
            "https://user:pass@localhost:8080",
            "http://test/path",
            "socks5://localhost",
        ] {
            let p = Settings {
                proxy: ProxyMode::Custom,
                address: bad.into(),
                ..Default::default()
            };
            assert!(api.configure(&p).is_err());
            assert!(Arc::ptr_eq(&old, &api.routes()));
        }
        for url in [
            "http://127.0.0.1:7890",
            "socks5://127.0.0.1:1080",
            "socks5h://127.0.0.1:1080",
        ] {
            let p = Settings {
                proxy: ProxyMode::Custom,
                address: url.into(),
                ..Default::default()
            };
            api.configure(&p).unwrap();
            assert_eq!(worker.routes().settings, p);
        }
    }
}
impl Settings {
    pub const TIMEOUTS: [u64; 4] = [3, 5, 10, 15];
    pub fn validate(&mut self) {
        if !Self::TIMEOUTS.contains(&self.timeout) {
            self.timeout = 3;
        }
        self.retries = self.retries.min(3);
    }
    pub fn proxy_url(address: &str) -> Result<Url> {
        let url =
            Url::parse(address.trim()).context("请填写完整代理地址，例如 http://127.0.0.1:7890")?;
        ensure!(
            matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h")
                && url.host().is_some()
                && url.port_or_known_default().is_some()
                && matches!(url.path(), "" | "/")
                && url.query().is_none()
                && url.fragment().is_none()
                && url.username().is_empty()
                && url.password().is_none(),
            "代理只接受 HTTP(S) 或 SOCKS5(H) 主机和端口，请勿填写密码或路径"
        );
        Ok(url)
    }
    pub fn client(&self, oauth: bool) -> Result<Client> {
        let mut builder = Client::builder()
            .user_agent(concat!(
                "osuFun/",
                env!("CARGO_PKG_VERSION"),
                " (",
                env!("CARGO_PKG_REPOSITORY"),
                ")"
            ))
            .connect_timeout(Duration::from_secs(self.timeout))
            .timeout(Duration::from_secs((self.timeout * 2).max(10)));
        if oauth {
            builder = builder.redirect(Policy::none());
        } else {
            let mut headers = reqwest::header::HeaderMap::new();
            headers.insert(
                reqwest::header::REFERER,
                reqwest::header::HeaderValue::from_static(env!("CARGO_PKG_REPOSITORY")),
            );
            builder = builder.default_headers(headers);
        }
        match self.proxy {
            ProxyMode::System => {}
            ProxyMode::Direct => builder = builder.no_proxy(),
            ProxyMode::Custom => {
                builder = builder.proxy(Proxy::all(Self::proxy_url(&self.address)?)?)
            }
        }
        Ok(builder.build()?)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Sayo,
    Official,
    Images,
    Assets,
    Audio,
    Download,
    Direct,
    Avatar,
}

impl Service {
    pub const ALL: [Self; 8] = [
        Self::Sayo,
        Self::Official,
        Self::Images,
        Self::Assets,
        Self::Audio,
        Self::Download,
        Self::Direct,
        Self::Avatar,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Sayo => "Sayobot · 谱面",
            Self::Official => "osu! · 官网与 API",
            Self::Images => "Sayobot · 封面",
            Self::Assets => "osu! · 封面",
            Self::Audio => "osu! · 试听",
            Self::Download => "Sayobot · 下载",
            Self::Direct => "osu.direct · 下载",
            Self::Avatar => "osu! · 头像",
        }
    }
    fn probe_url(self) -> &'static str {
        match self {
            Self::Sayo => "https://api.sayobot.cn/home",
            Self::Official => "https://osu.ppy.sh/docs/",
            Self::Images => "https://a.sayobot.cn/beatmaps/873811/covers/cover.jpg",
            Self::Assets => "https://assets.ppy.sh/beatmaps/873811/covers/cover.jpg",
            Self::Audio => "https://b.ppy.sh/preview/873811.mp3",
            Self::Download => "https://dl.sayobot.cn/",
            Self::Direct => "https://osu.direct/",
            Self::Avatar => "https://a.ppy.sh/2",
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Health {
    failures: u8,
    until: Option<Instant>,
    latency: Option<Duration>,
    probe_pending: bool,
}

pub struct Routes {
    pub settings: Settings,
    pub client: Client,
    official: RwLock<Option<Arc<Mutex<Catalog>>>>,
    health: Mutex<[Health; Service::ALL.len()]>,
}

#[derive(Clone)]
pub struct Api(Arc<RwLock<Arc<Routes>>>);

impl Api {
    #[cfg(test)]
    pub fn new() -> Result<Self> {
        Self::with(&Settings::default())
    }
    pub fn with(settings: &Settings) -> Result<Self> {
        Ok(Self(Arc::new(RwLock::new(Routes::new(settings)?))))
    }
    pub fn routes(&self) -> Arc<Routes> {
        self.0.read().unwrap().clone()
    }
    pub fn client(&self) -> Client {
        self.routes().client.clone()
    }
    pub fn configure(&self, settings: &Settings) -> Result<()> {
        let next = Routes::new(settings)?;
        *self.0.write().unwrap() = next;
        Ok(())
    }
}

pub fn transient(error: &anyhow::Error) -> bool {
    error.downcast_ref::<reqwest::Error>().is_some_and(|e| {
        e.status().map_or_else(
            || e.is_connect() || e.is_timeout() || e.is_body() || e.is_request(),
            |s| s.is_server_error() || s.as_u16() == 408,
        )
    }) || error.downcast_ref::<std::io::Error>().is_some_and(|e| {
        matches!(
            e.kind(),
            std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::TimedOut
                | std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::ConnectionAborted
        )
    })
}

impl Routes {
    fn new(settings: &Settings) -> Result<Arc<Self>> {
        Ok(Arc::new(Self {
            client: settings.client(false)?,
            settings: settings.clone(),
            official: Default::default(),
            health: Default::default(),
        }))
    }
    pub fn set_account(&self, options: &Options) {
        let api = Catalog::with_settings(options, &self.settings)
            .ok()
            .map(|v| Arc::new(Mutex::new(v)));
        *self.official.write().unwrap() = api;
    }
    pub fn catalog(&self) -> Option<Arc<Mutex<Catalog>>> {
        self.official.read().unwrap().clone()
    }
    fn health(&self, s: Service) -> Health {
        self.health.lock().unwrap()[s as usize]
    }
    pub fn wait_for(&self, s: Service) -> Duration {
        self.health(s)
            .until
            .map(|t| t.saturating_duration_since(Instant::now()))
            .unwrap_or_default()
    }
    pub fn cooling(&self, s: Service) -> bool {
        !self.wait_for(s).is_zero()
    }
    pub fn record(self: &Arc<Self>, service: Service, elapsed: Option<Duration>) {
        let mut states = self.health.lock().unwrap();
        let h = &mut states[service as usize];
        if let Some(latency) = elapsed {
            *h = Health {
                latency: Some(latency),
                probe_pending: h.probe_pending,
                ..Default::default()
            };
            return;
        }
        h.failures = h.failures.saturating_add(1);
        if h.failures < 2 || h.until.is_some_and(|until| until > Instant::now()) {
            return;
        }
        let delay = Duration::from_secs(30);
        h.until = Some(Instant::now() + delay);
        if h.probe_pending {
            return;
        }
        h.probe_pending = true;
        let weak = Arc::downgrade(self);
        // Reuse a single timer across rapid failure/recovery cycles. A proxy
        // change drops the old client even when its timer hasn't fired yet.
        std::thread::spawn(move || {
            loop {
                let Some(routes) = weak.upgrade() else { break };
                let until = {
                    let mut states = routes.health.lock().unwrap();
                    let h = &mut states[service as usize];
                    let Some(until) = h.until else {
                        h.probe_pending = false;
                        break;
                    };
                    until
                };
                if let Some(left) = until.checked_duration_since(Instant::now()) {
                    drop(routes);
                    std::thread::sleep(left);
                } else {
                    routes.probe(service);
                }
            }
        });
    }
    pub fn probe(self: &Arc<Self>, s: Service) -> String {
        let start = Instant::now();
        let response = self.client.head(s.probe_url()).send();
        match response {
            Ok(r) if !r.status().is_server_error() => {
                let latency = start.elapsed();
                self.record(s, Some(latency));
                if r.status().is_success() {
                    format!("{} ms", latency.as_millis())
                } else {
                    format!("{} ms · HTTP {}", latency.as_millis(), r.status().as_u16())
                }
            }
            _ => {
                self.record(s, None);
                "连接失败".into()
            }
        }
    }

    // Keep a search on its current provider so opaque cursors stay meaningful.
    pub fn pair(
        self: &Arc<Self>,
        domestic: Service,
        official: Service,
        enabled: bool,
        current: Option<Service>,
    ) -> Vec<Service> {
        if !enabled {
            return vec![domestic];
        }
        let official_first = match self.settings.preference {
            Preference::Official => true,
            Preference::Domestic => false,
            Preference::Auto => {
                match (self.health(domestic).latency, self.health(official).latency) {
                    (Some(a), Some(b)) => b < a,
                    (None, Some(_)) => true,
                    _ => false,
                }
            }
        };
        let mut order = vec![domestic, official];
        if current.map_or(official_first, |v| v == official) {
            order.reverse();
        }
        if !self.settings.fallback {
            order.truncate(1);
        }
        order
    }

    pub fn try_sources<T>(
        self: &Arc<Self>,
        services: &[Service],
        mut run: impl FnMut(Service) -> Result<T>,
    ) -> Result<T> {
        let mut error = None;
        let mut retry = Vec::from(services);
        for attempt in 0..=self.settings.retries {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(200 << (attempt - 1)));
            }
            let mut again = Vec::new();
            for &service in &retry {
                if attempt == 0 && self.cooling(service) {
                    continue;
                }
                let start = Instant::now();
                match run(service) {
                    Ok(value) => {
                        self.record(service, Some(start.elapsed()));
                        return Ok(value);
                    }
                    Err(e) => {
                        if transient(&e) {
                            self.record(service, None);
                            again.push(service);
                        }
                        error = Some(e.context(service.label()));
                    }
                }
            }
            if again.is_empty() {
                break;
            }
            retry = again;
        }
        Err(error.unwrap_or_else(|| anyhow::anyhow!("服务暂不可用，稍后将自动检测连接")))
    }
}
