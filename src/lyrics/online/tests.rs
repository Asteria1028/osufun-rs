use super::*;
use std::sync::Arc;

fn example(artist: &str, title: &str, seconds: u64) -> Song {
    Song {
        sid: 0,
        artist: artist.into(),
        title: title.into(),
        seconds,
        native: None,
    }
}

#[test]
fn saved_versions_do_not_store_temporary_keys_or_switch_sources() -> Result<()> {
    let row = Candidate {
        id: TrackId::Kugou {
            id: "123".into(),
            key: "temporary-site-key".into(),
        },
        title: "Local test".into(),
        artist: "Test artist".into(),
        seconds: 30,
        source: Source::Kugou,
        synced: true,
    };
    let public = serde_json::to_string(&row.choice())?;
    assert!(!public.contains("temporary-site-key"));
    let choice: Choice = serde_json::from_str(&public)?;
    assert!(choice.allowed(Source::Auto) && choice.allowed(Source::Kugou));
    assert!(!choice.allowed(Source::Netease));
    let provider = Provider::default();
    assert!(
        provider
            .lookup(
                &Api::new()?,
                &example("A", "B", 30),
                Source::Netease,
                Request::Restore(choice),
                &AtomicBool::new(false)
            )
            .is_err()
    );
    assert!(provider.next.lock().unwrap().iter().all(Option::is_none));
    Ok(())
}

#[test]
fn automatic_order_and_cancelled_requests() -> Result<()> {
    let api = Api::new()?;
    let provider = Provider::default();
    let song = example("Artist", "Track", 170);
    assert_eq!(
        Source::Auto.sites(),
        &[Source::Netease, Source::Kugou, Source::Lrclib]
    );
    assert_eq!(Source::Kugou.sites(), &[Source::Kugou]);
    let cancel = AtomicBool::new(true);
    assert!(
        provider
            .lookup(&api, &song, Source::Auto, Request::Match, &cancel)
            .is_err()
    );
    assert!(
        provider
            .lookup(
                &api,
                &song,
                Source::Auto,
                Request::Search("  ".into()),
                &AtomicBool::new(false)
            )
            .is_err()
    );
    assert!(provider.next.lock().unwrap().iter().all(Option::is_none));
    Ok(())
}

#[test]
#[ignore = "Queries KuGou for public example lyrics with translations"]
fn live_kugou_translations() -> Result<()> {
    let api = Api::new()?;
    let provider = Provider::default();
    let cancel = AtomicBool::new(false);
    let mut translated = 0;
    for song in [
        example("YOASOBI", "アイドル (TV Size)", 90),
        example("ClariS", "コネクト", 272),
        example("Adele", "Hello", 295),
    ] {
        if let Lookup::Found {
            sheet: Sheet::Synced(lines),
            source: Source::Kugou,
            different_length: false,
        } = provider.lookup(&api, &song, Source::Kugou, Request::Match, &cancel)?
        {
            let count = lines
                .iter()
                .filter(|(_, line)| line.translation.is_some())
                .count();
            println!(
                "{}: {count}/{} lines with translations",
                song.title,
                lines.len()
            );
            translated += count;
        }
    }
    ensure!(translated > 0, "no KuGou translations found");
    Ok(())
}

#[test]
#[ignore = "Requests metadata and lyrics for public examples from the three lyric sites"]
fn live_lyrics() -> Result<()> {
    let api = Api::new()?;
    let cancel = AtomicBool::new(false);
    let provider = Provider::default();
    let mut native = example("YOASOBI", "Idol", 213);
    native.native = Some(Arc::new(("アイドル".into(), String::new())));
    let mut tv = example("ClariS", "Connect (TV Size)", 93);
    tv.native = Some(Arc::new(("コネクト (TV Size)".into(), String::new())));
    let mut failures = Vec::new();
    for (source, song) in [
        (Source::Netease, example("林俊杰", "江南", 268)),
        (Source::Kugou, example("YOASOBI", "アイドル (TV Size)", 90)),
        (
            Source::Lrclib,
            example("Rick Astley", "Never Gonna Give You Up", 213),
        ),
        (Source::Auto, native),
        (Source::Auto, tv),
    ] {
        let outcome = provider.lookup(&api, &song, source, Request::Match, &cancel);
        match outcome {
            Ok(Lookup::Found {
                sheet: Sheet::Synced(lines),
                source: site,
                different_length: false,
            }) if lines.len() > 5 => {
                println!(
                    "{} matched {} via {} ({} timestamps, {} translations)",
                    source.label(),
                    song.title,
                    site.label(),
                    lines.len(),
                    lines
                        .iter()
                        .filter(|(_, line)| line.translation.is_some())
                        .count()
                );
            }
            Ok(Lookup::Choices(rows)) => failures.push(format!(
                "{}: {} candidates, no synced match",
                source.label(),
                rows.len()
            )),
            Err(e) => failures.push(format!("{}: {e}", source.label())),
            _ => failures.push(format!("{}: missing synced result", source.label())),
        }
    }
    ensure!(failures.is_empty(), "{}", failures.join(", "));
    // 手动搜索时仍允许选择原曲，但不能把长版的时间戳套在剪辑音轨上。
    let song = example("林俊杰", "江南 (Cut Ver.)", 95);
    let Lookup::Choices(rows) = provider.lookup(
        &api,
        &song,
        Source::Netease,
        Request::Search("林俊杰 江南".into()),
        &cancel,
    )?
    else {
        bail!("manual search did not return any versions")
    };
    let chosen = rows
        .into_iter()
        .find(|c| c.rank(&song).0 == Confidence::SameSong)
        .ok_or_else(|| anyhow::anyhow!("full recording not found"))?;
    let result = provider.lookup(
        &api,
        &song,
        Source::Netease,
        Request::Select(chosen),
        &cancel,
    )?;
    ensure!(
        matches!(result,Lookup::Found{sheet:Sheet::Plain(lines),different_length:true,..} if lines.len()>5),
        "unsafe timing for a cut"
    );
    Ok(())
}
