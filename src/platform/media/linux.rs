//! MPRIS 会话只在播放本机音乐时注册，连接与信号发送均在后台执行。
use super::*;
use async_channel::Receiver;
use gpui_kit::Task;
use std::collections::HashMap;
use zbus::{
    connection::Builder,
    zvariant::{ObjectPath, Value},
};

const PATH: &str = "/org/mpris/MediaPlayer2";

pub(crate) struct Target;
impl Target {
    pub fn new(_: &Window) -> Self {
        Self
    }
}
struct Root;
#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    #[zbus(property)]
    fn identity(&self) -> &str {
        "osu!fun"
    }
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec![]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        vec![]
    }
}

struct Player {
    tx: Sender<Command>,
    track: TrackInfo,
}
#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play(&self) {
        let _ = self.tx.try_send(Command::Play);
    }
    fn pause(&self) {
        let _ = self.tx.try_send(Command::Pause);
    }
    fn play_pause(&self) {
        let _ = self.tx.try_send(Command::Toggle);
    }
    fn next(&self) {
        let _ = self.tx.try_send(Command::Next);
    }
    fn previous(&self) {
        let _ = self.tx.try_send(Command::Previous);
    }
    fn stop(&self) {
        let _ = self.tx.try_send(Command::Stop);
    }
    #[zbus(property)]
    fn playback_status(&self) -> &str {
        if self.track.paused {
            "Paused"
        } else {
            "Playing"
        }
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, Value<'static>> {
        let path = ObjectPath::try_from(format!("/org/mpris/MediaPlayer2/track/{}", self.track.id))
            .expect("numeric id");
        HashMap::from([
            ("mpris:trackid".into(), Value::from(path)),
            ("xesam:title".into(), Value::from(self.track.title.clone())),
            (
                "xesam:artist".into(),
                Value::from(vec![self.track.artist.clone()]),
            ),
        ])
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        false
    }
}

pub(crate) struct Session {
    updates: Sender<TrackInfo>,
    _service: Task<()>,
}

async fn serve(tx: Sender<Command>, rx: Receiver<TrackInfo>) -> anyhow::Result<()> {
    let Ok(track) = rx.recv().await else {
        return Ok(());
    };
    let connection = Builder::session()?
        .serve_at(PATH, Root)?
        .serve_at(
            PATH,
            Player {
                tx: tx.clone(),
                track,
            },
        )?
        .name(format!(
            "org.mpris.MediaPlayer2.osufun.instance{}",
            std::process::id()
        ))?
        .build()
        .await?;
    let interface = connection
        .object_server()
        .interface::<_, Player>(PATH)
        .await?;
    let _ = tx.try_send(Command::Connected);
    while let Ok(track) = rx.recv().await {
        let (changed, status) = {
            let mut player = interface.get_mut().await;
            let changed = player.track.id != track.id;
            let status = player.track.paused != track.paused;
            player.track = track;
            (changed, status)
        };
        let player = interface.get().await;
        if changed {
            player.metadata_changed(interface.signal_emitter()).await?;
        }
        if status {
            player
                .playback_status_changed(interface.signal_emitter())
                .await?;
        }
    }
    Ok(())
}

impl Session {
    pub fn new(_: &Target, tx: Sender<Command>, cx: &App) -> anyhow::Result<Self> {
        let (updates, rx) = async_channel::bounded(1);
        let task = cx.background_executor().spawn(async move {
            if let Err(e) = serve(tx.clone(), rx).await {
                eprintln!("系统媒体控制不可用：{e:#}");
                let _ = tx.try_send(Command::Unavailable);
            }
        });
        Ok(Self {
            updates,
            _service: task,
        })
    }
    pub fn update(&mut self, track: TrackInfo) -> anyhow::Result<()> {
        self.updates
            .force_send(track)
            .map_err(|_| anyhow::anyhow!("媒体会话已关闭"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    #[ignore = "run using dbus-run-session with a private session bus"]
    fn private_bus_dispatches_buttons_and_updates_status() -> anyhow::Result<()> {
        let (commands, outputs) = async_channel::bounded(8);
        let (updates, rx) = async_channel::bounded(1);
        let song = |id, paused| TrackInfo {
            id,
            paused,
            title: format!("Test {id}"),
            artist: "Artist".into(),
        };
        updates.try_send(song(3, false)).unwrap();
        let worker = std::thread::spawn(move || zbus::block_on(serve(commands, rx)));
        let conn = zbus::blocking::Connection::session()?;
        let proxy = zbus::blocking::Proxy::new(
            &conn,
            format!(
                "org.mpris.MediaPlayer2.osufun.instance{}",
                std::process::id()
            ),
            PATH,
            "org.mpris.MediaPlayer2.Player",
        )?;
        let wait = |value| {
            let start = Instant::now();
            while proxy
                .get_property::<String>("PlaybackStatus")
                .ok()
                .as_deref()
                != Some(value)
            {
                assert!(start.elapsed() < Duration::from_secs(4), "expected {value}");
                std::thread::sleep(Duration::from_millis(15));
            }
        };
        wait("Playing");
        assert_eq!(outputs.recv_blocking()?, Command::Connected);
        let meta = proxy.get_property::<HashMap<String, zbus::zvariant::OwnedValue>>("Metadata")?;
        assert_eq!(<&str>::try_from(&meta["xesam:title"])?, "Test 3");
        for (name, command) in [
            ("Play", Command::Play),
            ("Pause", Command::Pause),
            ("PlayPause", Command::Toggle),
            ("Next", Command::Next),
            ("Previous", Command::Previous),
            ("Stop", Command::Stop),
        ] {
            let _: () = proxy.call(name, &())?;
            assert_eq!(outputs.try_recv()?, command);
        }
        updates.try_send(song(4, true)).unwrap();
        wait("Paused");
        let meta = proxy.get_property::<HashMap<String, zbus::zvariant::OwnedValue>>("Metadata")?;
        assert_eq!(<&str>::try_from(&meta["xesam:title"])?, "Test 4");
        drop(updates);
        worker.join().unwrap()?;
        Ok(())
    }
}
