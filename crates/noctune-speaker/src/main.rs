use anyhow::{Context, Result};
use clap::{ArgGroup, Args, Parser, Subcommand};
use noctune_audio::list_output_devices;
use noctune_speaker::{
    LoginMethod, PairOptions, PairSource, ResolvedRunConfig,
    RunCliOverrides, ShutdownListener, SpeakerDaemon, SpeakerDaemonOptions, SpeakerProviderMode,
    SpeakerQuality, SpeakerRelayMode, SpeakerTomlConfig, SpeakerUncensorMode, login, pair_speaker,
    speaker_status, unpair_speaker,
};
use serde::Serialize;
use std::path::PathBuf;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "noctune-speaker",
    version,
    about = "Headless Noctune Connect v2 speaker daemon and CLI"
)]
struct Cli {
    /// Path to TOML configuration file
    #[arg(short = 'c', long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,

    /// Override Noctune config/auth/state root directory
    #[arg(long, global = true, value_name = "PATH")]
    data_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Sign in to Yandex Music in the terminal
    Login(LoginArgs),
    /// Pair this speaker with a Noctune Connect room
    Pair(PairArgs),
    /// Show Yandex Music auth and Noctune Connect pairing status
    Status,
    /// Unpair this speaker from its Noctune Connect room
    Unpair,
    /// List available audio output devices
    Devices(DevicesArgs),
    /// Run the headless speaker daemon
    Run(RunArgs),
}

#[derive(Debug, Args)]
#[command(group(
    ArgGroup::new("auth_mode")
        .args(["token", "qr", "device_code"])
        .multiple(false)
))]
struct LoginArgs {
    /// Authenticate directly with an OAuth token or redirect URL
    #[arg(long, value_name = "TOKEN_OR_URL")]
    token: Option<String>,

    /// Sign in via Yandex ID Magic QR code
    #[arg(long)]
    qr: bool,

    /// Sign in via Yandex OAuth device code
    #[arg(long)]
    device_code: bool,

    /// Render QR codes using pure ASCII (# and spaces) instead of UTF-8 half-blocks
    #[arg(long)]
    ascii: bool,
}

#[derive(Debug, Args)]
#[command(group(
    ArgGroup::new("pair_source")
        .args(["code", "qr", "sync_key"])
        .required(true)
        .multiple(false)
))]
struct PairArgs {
    /// 8-character SPAKE2 pairing code (NC-XXXX-XXXX or XXXX-XXXX)
    #[arg(long, value_name = "CODE")]
    code: Option<String>,

    /// Noctune Connect v2 pairing QR URI (noctune-connect://v2/pair?...)
    #[arg(long, value_name = "URI")]
    qr: Option<String>,

    /// Cloud Sync key (NSYNC1-... or >= 12-char passphrase)
    #[arg(long, value_name = "KEY")]
    sync_key: Option<String>,

    /// Display name for this speaker in Noctune Connect
    #[arg(long, value_name = "NAME")]
    name: Option<String>,

    /// Relay mode override
    #[arg(long, value_enum)]
    relay_mode: Option<SpeakerRelayMode>,

    /// Custom relay HTTP/WS URL
    #[arg(long, value_name = "URL")]
    relay_url: Option<String>,
}

#[derive(Debug, Args)]
struct DevicesArgs {
    /// Output device list as JSON
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct RunArgs {
    /// Speaker display name in Noctune Connect
    #[arg(long, value_name = "NAME")]
    name: Option<String>,

    /// Output audio device name (or "default")
    #[arg(long, value_name = "NAME")]
    audio_device: Option<String>,

    /// Preferred local stream quality (never overwritten by 2PC transfer)
    #[arg(long, value_enum)]
    quality: Option<SpeakerQuality>,

    /// Initial volume (0-100; defaults to 70, clamped to --max-volume)
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
    volume: Option<u8>,

    /// Hard volume ceiling (1-100) enforced on local and remote commands
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=100))]
    max_volume: Option<u8>,

    /// Seconds of pause/idle before releasing audio output device (0 disables)
    #[arg(long, value_name = "N")]
    idle_release_secs: Option<u64>,

    /// Rolling stream cache size in MiB
    #[arg(long, value_name = "N")]
    cache_mb: Option<u64>,

    /// Override stream cache directory
    #[arg(long, value_name = "PATH")]
    cache_dir: Option<PathBuf>,

    /// Relay mode override
    #[arg(long, value_enum)]
    relay_mode: Option<SpeakerRelayMode>,

    /// Custom relay HTTP/WS URL
    #[arg(long, value_name = "URL")]
    relay_url: Option<String>,

    /// Uncensor (Original & Explicit versions) policy: inherit from controller (default), force on, or force off
    #[arg(long, value_enum)]
    uncensor: Option<SpeakerUncensorMode>,

    /// Remote HTTP(S) Uncensor replacement manifest URL (repeatable)
    #[arg(long = "uncensor-manifest", value_name = "URL")]
    uncensor_manifests: Vec<String>,

    /// Local directory with `<track_id>.{flac,wav,mp3,m4a,ogg,opus}` uncensored audio overrides
    #[arg(long, value_name = "PATH")]
    local_audio_dir: Option<PathBuf>,

    /// Use deterministic null audio sink instead of ALSA/PipeWire hardware
    #[arg(long)]
    headless_audio: bool,

    /// Allow running without saved Yandex Music login (for local overrides or testing)
    #[arg(long)]
    allow_unauthenticated: bool,

    /// YouTube Music proxy URL (socks5h://, socks5:// auto-upgraded to socks5h://, http://, https://; Yandex Music always stays direct)
    #[arg(long, value_name = "URL")]
    yt_proxy: Option<String>,

    /// Host an authenticated Connect LAN YouTube Music gateway for mobile/desktop peers
    #[arg(long, conflicts_with = "no_yt_lan_gateway")]
    yt_lan_gateway: bool,

    /// Disable the Connect LAN YouTube Music gateway even if enabled in TOML config
    #[arg(long)]
    no_yt_lan_gateway: bool,

    /// TCP listen port for the Connect LAN YouTube Music gateway [default: 47480]
    #[arg(long, value_name = "PORT")]
    yt_lan_gateway_port: Option<u16>,

    /// Music provider mode override: hybrid, yandex-only, or youtube-only (no Yandex login required)
    #[arg(long, value_enum)]
    provider_mode: Option<SpeakerProviderMode>,
}

#[derive(Debug, Serialize)]
struct DeviceJsonEntry {
    name: String,
    is_default: bool,
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("noctune_speaker=info,noctune_core=warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .try_init();
}

#[cfg(all(target_os = "linux", target_env = "gnu", feature = "lite"))]
fn configure_lite_allocator() {
    // Values from glibc <malloc.h> on Linux.
    const M_TRIM_THRESHOLD: std::ffi::c_int = -1;
    const M_MMAP_THRESHOLD: std::ffi::c_int = -3;
    const M_ARENA_MAX: std::ffi::c_int = -8;
    unsafe extern "C" {
        fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
    }
    // SAFETY: `mallopt` is safe to invoke on glibc Linux at startup before worker threads
    // allocate heavily; it only adjusts allocator arena/mmap/trim thresholds.
    unsafe {
        let _ = mallopt(M_ARENA_MAX, 2);
        let _ = mallopt(M_TRIM_THRESHOLD, 128 * 1024);
        let _ = mallopt(M_MMAP_THRESHOLD, 128 * 1024);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu", feature = "lite")))]
fn configure_lite_allocator() {}

fn main() -> Result<()> {
    noctune_core::init_tls_crypto_provider();
    // Configure glibc arena/mmap/trim thresholds BEFORE Tokio spawns worker threads.
    configure_lite_allocator();
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    if cfg!(feature = "lite") {
        builder.worker_threads(2);
    }
    let rt = builder
        .enable_all()
        .build()
        .context("failed building Tokio runtime")?;
    rt.block_on(async_main())
}

fn ensure_data_dir(dir: Option<&std::path::Path>) -> Result<()> {
    if let Some(dir) = dir {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("failed creating data_dir {}", dir.display()))?;
    }
    Ok(())
}

fn resolve_run_config(
    toml_cfg: &SpeakerTomlConfig,
    args: RunArgs,
    cli_data_dir: Option<PathBuf>,
) -> Result<ResolvedRunConfig> {
    let yt_lan_gateway = if args.yt_lan_gateway {
        Some(true)
    } else if args.no_yt_lan_gateway {
        Some(false)
    } else {
        None
    };
    ResolvedRunConfig::resolve(
        toml_cfg,
        &RunCliOverrides {
            name: args.name,
            audio_device: args.audio_device,
            quality: args.quality,
            volume: args.volume,
            max_volume: args.max_volume,
            idle_release_secs: args.idle_release_secs,
            cache_mb: args.cache_mb,
            cache_dir: args.cache_dir,
            data_dir: cli_data_dir,
            relay_mode: args.relay_mode,
            relay_url: args.relay_url,
            uncensor: args.uncensor,
            uncensor_manifests: args.uncensor_manifests,
            local_audio_dir: args.local_audio_dir,
            headless_audio: args.headless_audio,
            yt_proxy: args.yt_proxy,
            yt_lan_gateway,
            yt_lan_gateway_port: args.yt_lan_gateway_port,
            provider_mode: args.provider_mode,
        },
    )
}

async fn async_main() -> Result<()> {
    init_tracing();
    let cli = Cli::parse();

    let toml_cfg = match cli.config.as_deref() {
        Some(path) => SpeakerTomlConfig::load_from_path(path)?,
        None => SpeakerTomlConfig::default(),
    };

    let effective_data_dir = cli.data_dir.clone().or_else(|| toml_cfg.data_dir.clone());
    if let Some(ref dir) = effective_data_dir {
        noctune_api::set_auth_root(dir.clone());
        noctune_cache::set_storage_root(dir.clone());
    }

    match cli.command {
        Command::Login(args) => {
            ensure_data_dir(effective_data_dir.as_deref())?;
            let method = if let Some(tok) = args.token {
                LoginMethod::Token(tok)
            } else if args.qr {
                LoginMethod::MagicQr { ascii: args.ascii }
            } else if args.device_code {
                LoginMethod::DeviceCode { ascii: args.ascii }
            } else {
                LoginMethod::Auto { ascii: args.ascii }
            };
            let saved = login(method, None).await?;
            println!(
                "Signed in to Yandex Music: uid={} login={}",
                saved.uid, saved.login
            );
        }
        Command::Pair(args) => {
            ensure_data_dir(effective_data_dir.as_deref())?;
            let (source, is_qr) = if let Some(code) = args.code {
                (PairSource::Code(code), false)
            } else if let Some(qr) = args.qr {
                (PairSource::Qr(qr), true)
            } else if let Some(sync_key) = args.sync_key {
                (PairSource::SyncKey(sync_key), false)
            } else {
                unreachable!("clap ArgGroup enforces one required pairing source");
            };

            let (relay_mode, relay_url) = if is_qr {
                (args.relay_mode, args.relay_url)
            } else {
                (
                    args.relay_mode.or(toml_cfg.relay_mode),
                    args.relay_url.or_else(|| toml_cfg.relay_url.clone()),
                )
            };

            let name = args.name.or_else(|| toml_cfg.name.clone());
            let outcome = pair_speaker(PairOptions {
                source,
                name,
                relay_mode,
                relay_url,
                data_dir: None,
                coordinator_pk_override: None,
            })
            .await?;

            println!("Paired successfully:");
            println!("  room_id:     {}", outcome.room_id);
            println!("  device_id:   {}", outcome.device_id);
            println!("  device_name: {}", outcome.device_name);
            println!("  relay_url:   {}", outcome.relay_url);
        }
        Command::Status => {
            let st = speaker_status(None);
            match (st.auth_uid, st.auth_login) {
                (Some(uid), Some(login_name)) => {
                    println!("Yandex Music: signed in (uid={uid}, login={login_name})");
                }
                (Some(uid), None) => {
                    println!("Yandex Music: signed in (uid={uid})");
                }
                _ => {
                    println!("Yandex Music: not signed in");
                }
            }
            println!("Connect:");
            println!("  enabled:         {}", st.connect_enabled);
            println!(
                "  room_id:         {}",
                st.room_id.as_deref().unwrap_or("<not paired>")
            );
            println!("  device_id:       {}", st.device_id);
            println!("  device_name:     {}", st.device_name);
            println!("  device_kind:     speaker");
            println!("  relay_mode:      {:?}", st.relay_mode);
            println!(
                "  relay_url:       {}",
                st.relay_url.as_deref().unwrap_or("<unset>")
            );
            println!("  trusted_devices: {}", st.trusted_device_count);
        }
        Command::Unpair => {
            ensure_data_dir(effective_data_dir.as_deref())?;
            unpair_speaker(None)?;
            println!("Speaker unpaired and Noctune Connect disabled.");
        }
        Command::Devices(args) => {
            let devs = list_output_devices()?;
            if args.json {
                let entries: Vec<DeviceJsonEntry> = devs
                    .into_iter()
                    .map(|d| DeviceJsonEntry {
                        name: d.name,
                        is_default: d.is_default,
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&entries)?);
            } else if devs.is_empty() {
                println!("No audio output devices found.");
            } else {
                for d in devs {
                    let marker = if d.is_default { "*" } else { " " };
                    println!("{marker} {}", d.name);
                }
            }
        }
        Command::Run(args) => {
            ensure_data_dir(effective_data_dir.as_deref())?;
            let allow_unauthenticated = args.allow_unauthenticated;
            let resolved = resolve_run_config(&toml_cfg, args, cli.data_dir)?;

            tracing::info!(
                quality = %resolved.quality,
                volume = resolved.volume,
                max_volume = resolved.max_volume,
                idle_release_secs = resolved.idle_release_secs,
                cache_mb = resolved.cache_mb,
                uncensor = %resolved.uncensor,
                uncensor_manifests = resolved.uncensor_manifests.len(),
                headless_audio = resolved.headless_audio,
                yt_proxy_configured = resolved.yt_proxy.is_some(),
                yt_lan_gateway = resolved.yt_lan_gateway,
                yt_lan_gateway_port = resolved.yt_lan_gateway_port,
                provider_mode = ?resolved.provider_mode,
                "Starting noctune-speaker daemon"
            );

            let shutdown_listener = ShutdownListener::register();
            let daemon = SpeakerDaemon::start(SpeakerDaemonOptions {
                config: resolved,
                isolated_dir: None,
                coordinator_pk_override: None,
                allow_unauthenticated,
                bus_suffix: None,
            })
            .await?;

            daemon.run_until_shutdown(shutdown_listener.wait()).await?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid_and_parses_subcommands() {
        Cli::command().debug_assert();

        let parsed = Cli::try_parse_from([
            "noctune-speaker",
            "--config",
            "/etc/noctune-speaker/noctune-speaker.toml",
            "--data-dir",
            "/var/lib/noctune-speaker",
            "run",
            "--name",
            "Kitchen",
            "--quality",
            "high",
            "--volume",
            "65",
            "--max-volume",
            "80",
            "--idle-release-secs",
            "15",
            "--cache-mb",
            "256",
            "--uncensor",
            "on",
            "--uncensor-manifest",
            "https://example.com/list_v2.json",
            "--uncensor-manifest",
            "https://example.com/extra.json",
            "--local-audio-dir",
            "/srv/music/uncensor",
            "--headless-audio",
            "--yt-proxy",
            "socks5://127.0.0.1:1080",
            "--yt-lan-gateway",
            "--yt-lan-gateway-port",
            "47489",
            "--provider-mode",
            "youtube-only",
        ])
        .unwrap();
        assert_eq!(
            parsed.config,
            Some(PathBuf::from("/etc/noctune-speaker/noctune-speaker.toml"))
        );
        assert_eq!(
            parsed.data_dir,
            Some(PathBuf::from("/var/lib/noctune-speaker"))
        );
        match parsed.command {
            Command::Run(r) => {
                assert_eq!(r.name.as_deref(), Some("Kitchen"));
                assert_eq!(r.quality, Some(SpeakerQuality::High));
                assert_eq!(r.volume, Some(65));
                assert_eq!(r.max_volume, Some(80));
                assert_eq!(r.idle_release_secs, Some(15));
                assert_eq!(r.cache_mb, Some(256));
                assert_eq!(r.uncensor, Some(SpeakerUncensorMode::On));
                assert_eq!(
                    r.uncensor_manifests,
                    vec![
                        "https://example.com/list_v2.json",
                        "https://example.com/extra.json"
                    ]
                );
                assert_eq!(
                    r.local_audio_dir,
                    Some(PathBuf::from("/srv/music/uncensor"))
                );
                assert!(r.headless_audio);
                assert_eq!(r.yt_proxy.as_deref(), Some("socks5://127.0.0.1:1080"));
                assert!(r.yt_lan_gateway);
                assert_eq!(r.yt_lan_gateway_port, Some(47489));
                assert_eq!(r.provider_mode, Some(SpeakerProviderMode::YoutubeOnly));
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let def_run = Cli::try_parse_from(["noctune-speaker", "run"]).unwrap();
        match def_run.command {
            Command::Run(r) => {
                assert_eq!(r.yt_proxy, None);
                assert!(!r.yt_lan_gateway);
                assert_eq!(r.yt_lan_gateway_port, None);
                assert_eq!(r.provider_mode, None);
            }
            other => panic!("unexpected command: {other:?}"),
        }

        // pair enforces mutually exclusive required source
        assert!(Cli::try_parse_from(["noctune-speaker", "pair"]).is_err());
        assert!(
            Cli::try_parse_from([
                "noctune-speaker",
                "pair",
                "--code",
                "NC-1234-5678",
                "--qr",
                "noctune-connect://v2/pair?r=abc",
            ])
            .is_err()
        );
    }

    #[test]
    fn cli_yt_lan_gateway_port_overrides_toml_including_default() {
        use noctune_speaker::DEFAULT_YT_LAN_GATEWAY_PORT;
        let toml_cfg = SpeakerTomlConfig {
            yt_lan_gateway_port: 48123,
            ..Default::default()
        };

        let parse_run = |args: &[&str]| match Cli::try_parse_from(args).unwrap().command {
            Command::Run(r) => r,
            other => panic!("unexpected command: {other:?}"),
        };

        let inherited =
            resolve_run_config(&toml_cfg, parse_run(&["noctune-speaker", "run"]), None).unwrap();
        assert_eq!(inherited.yt_lan_gateway_port, 48123);

        let default_port_arg = DEFAULT_YT_LAN_GATEWAY_PORT.to_string();
        let reset_to_default = resolve_run_config(
            &toml_cfg,
            parse_run(&[
                "noctune-speaker",
                "run",
                "--yt-lan-gateway-port",
                &default_port_arg,
            ]),
            None,
        )
        .unwrap();
        assert_eq!(
            reset_to_default.yt_lan_gateway_port,
            DEFAULT_YT_LAN_GATEWAY_PORT
        );

        let custom = resolve_run_config(
            &toml_cfg,
            parse_run(&["noctune-speaker", "run", "--yt-lan-gateway-port", "49000"]),
            None,
        )
        .unwrap();
        assert_eq!(custom.yt_lan_gateway_port, 49000);
    }
}
