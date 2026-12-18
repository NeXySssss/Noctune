use noctune_api::auto_discover_token;
use noctune_core::PlayerCore;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let token = auto_discover_token().expect("OAuth token not found");
    let (core, _rx) = PlayerCore::start(Some("yandexmusic_smoke"), false).await?;
    core.set_volume(0.03); // safe whisper volume
    let acc = core.login_with_token(token).await?;
    println!("Logged in: {} (uid={})", acc.account.login, acc.account.uid);

    // Wait briefly for cached or synced likes
    for _ in 0..30 {
        if !core.state.read().liked_tracks.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    let likes = core.state.read().liked_tracks.clone();
    println!("Loaded {} liked tracks", likes.len());
    assert!(!likes.is_empty());

    core.play_queue(likes.into_iter().take(5).collect(), 0, false).await;
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;

    let st = core.state.read().clone();
    println!(
        "Playing: {:?} | badge={} | pos={:.2}s / {:.2}s | playing={}",
        st.current_track.as_ref().map(|t| t.display_title()),
        st.quality_badge,
        st.position_secs,
        st.duration_secs,
        st.is_playing
    );

    // Inspect gsr, playerctl, and our own PSS!
    let pid = std::process::id();
    let gsr = std::process::Command::new("gpu-screen-recorder")
        .arg("--list-application-audio")
        .output();
    if let Ok(o) = gsr {
        println!("GSR audio apps:\n{}", String::from_utf8_lossy(&o.stdout));
    }
    let pc = std::process::Command::new("playerctl")
        .args(["-p", "yandexmusic_smoke", "metadata"])
        .output();
    if let Ok(o) = pc {
        println!("MPRIS metadata:\n{}", String::from_utf8_lossy(&o.stdout));
    }
    if let Ok(smaps) = std::fs::read_to_string(format!("/proc/{pid}/smaps_rollup")) {
        for line in smaps.lines() {
            if line.starts_with("Pss:") || line.starts_with("Rss:") {
                println!("Memory {line}");
            }
        }
    }

    // Test seek + instant pause
    core.seek_secs(30.0).await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    println!("After seek(30s): pos={:.2}s", core.state.read().position_secs);
    core.pause();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    println!("After pause(): playing={}", core.state.read().is_playing);
    Ok(())
}
