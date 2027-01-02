use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::stream;
use http::{HeaderMap, Method, Request, Response, StatusCode};
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use noctune_ytmusic::{
    InnerTubeClientKind, NativeYtStreamResolver, YtCookieAuth, YtEndpointConfig,
    YtGatewayRouter, YtHomeItem, YtLanGatewayConfig, YtLanGatewayServer, YtLanPeer,
    YtLikeStatus, YtLyrics, YtMusicClient, YtMusicError, YtPeerKind, YtSearchFilter,
    YtStreamResolver, YtTrackCategory, YtTransportConfig, YtTransportStatus,
    derive_yt_gateway_token, is_allowed_yt_host, normalize_yt_proxy_url, parse_playlist_id,
};

type TestBody = UnsyncBoxBody<Bytes, std::io::Error>;

fn full_body(s: impl Into<Bytes>) -> TestBody {
    Full::new(s.into())
        .map_err(|never| match never {})
        .boxed_unsync()
}

#[derive(Clone, Debug)]
struct RecordedReq {
    method: String,
    uri: String,
    headers: Vec<(String, String)>,
    body: String,
}

async fn spawn_test_server<F, Fut>(handler: F) -> (SocketAddr, tokio::task::JoinHandle<()>)
where
    F: Fn(Request<Incoming>) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Response<TestBody>> + Send + 'static,
{
    let Ok(listener) = TcpListener::bind("127.0.0.1:0").await else {
        panic!("bind mock server failed");
    };
    let Ok(addr) = listener.local_addr() else {
        panic!("local_addr mock server failed");
    };
    let handler = Arc::new(handler);

    let handle = tokio::spawn(async move {
        let server = auto::Builder::new(TokioExecutor::new());
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let h = Arc::clone(&handler);
            let io = TokioIo::new(stream);
            let svc = service_fn(move |req| {
                let h = Arc::clone(&h);
                async move { Ok::<_, Infallible>(h(req).await) }
            });
            let conn = server.serve_connection(io, svc).into_owned();
            tokio::spawn(async move {
                let _ = conn.await;
            });
        }
    });

    (addr, handle)
}

async fn read_req(req: Request<Incoming>) -> (Method, String, HeaderMap, String) {
    let method = req.method().clone();
    let uri = req.uri().to_string();
    let headers = req.headers().clone();
    let body_bytes = req
        .into_body()
        .collect()
        .await
        .map(|c| c.to_bytes())
        .unwrap_or_default();
    let body = String::from_utf8_lossy(&body_bytes).into_owned();
    (method, uri, headers, body)
}

#[test]
fn proxy_url_normalization_and_validation() {
    // Auto-upgrade socks5:// -> socks5h://
    assert_eq!(
        normalize_yt_proxy_url("socks5://127.0.0.1:1080").unwrap(),
        "socks5h://127.0.0.1:1080"
    );
    assert_eq!(
        normalize_yt_proxy_url("SOCKS5://user:pass@proxy.local:1080").unwrap(),
        "socks5h://user:pass@proxy.local:1080"
    );
    // Bare host:port & user:pass@host:port default to socks5h://
    assert_eq!(
        normalize_yt_proxy_url("127.0.0.1:9050").unwrap(),
        "socks5h://127.0.0.1:9050"
    );
    assert_eq!(
        normalize_yt_proxy_url("alice:secret@10.0.0.5:1080").unwrap(),
        "socks5h://alice:secret@10.0.0.5:1080"
    );
    // HTTP / HTTPS preserved
    assert_eq!(
        normalize_yt_proxy_url("http://127.0.0.1:8080").unwrap(),
        "http://127.0.0.1:8080"
    );
    assert_eq!(
        normalize_yt_proxy_url("https://user:pass@proxy.example.com:8443/").unwrap(),
        "https://user:pass@proxy.example.com:8443"
    );

    // Invalid URLs rejected
    for bad in [
        "",
        "   ",
        "socks5://127.0.0.1:1080 extra",
        "ftp://127.0.0.1:21",
        "file:///etc/passwd",
        "no-port-host",
        "socks5://no-port",
    ] {
        assert!(
            normalize_yt_proxy_url(bad).is_err(),
            "expected '{bad}' to be rejected"
        );
    }
}

#[test]
fn playlist_id_parsing_and_host_allowlist_rules() {
    assert_eq!(
        parse_playlist_id("https://music.youtube.com/playlist?list=PL_TEST_123&si=xyz").as_deref(),
        Some("PL_TEST_123")
    );
    assert_eq!(
        parse_playlist_id("https://www.youtube.com/playlist?list=VLOLAK5uy_abc").as_deref(),
        Some("OLAK5uy_abc")
    );
    assert_eq!(parse_playlist_id("VLPL999").as_deref(), Some("PL999"));
    assert_eq!(parse_playlist_id("LM").as_deref(), Some("LM"));
    assert!(parse_playlist_id("   ").is_none());

    assert!(is_allowed_yt_host("music.youtube.com"));
    assert!(is_allowed_yt_host("www.youtube.com"));
    assert!(is_allowed_yt_host("youtubei.googleapis.com"));
    assert!(is_allowed_yt_host("rr1---sn-4g5e6ns7.googlevideo.com"));
    assert!(is_allowed_yt_host("i.ytimg.com"));
    assert!(is_allowed_yt_host("lh3.googleusercontent.com"));
    assert!(is_allowed_yt_host("yt3.ggpht.com"));

    assert!(!is_allowed_yt_host("evil-googlevideo.com"));
    assert!(!is_allowed_yt_host("example.com"));
    assert!(!is_allowed_yt_host("127.0.0.1"));
    assert!(!is_allowed_yt_host("[::1]"));
    assert!(!is_allowed_yt_host("169.254.169.254"));
}

#[tokio::test]
async fn mocked_innertube_guest_and_authenticated_flows() {
    let recorded: Arc<Mutex<Vec<RecordedReq>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded_srv = Arc::clone(&recorded);

    let (addr, handle) = spawn_test_server(move |req| {
        let recorded_srv = Arc::clone(&recorded_srv);
        async move {
            let (method, uri, headers, body) = read_req(req).await;
            let hdrs: Vec<(String, String)> = headers
                .iter()
                .filter_map(|(k, v)| v.to_str().ok().map(|vs| (k.as_str().to_string(), vs.to_string())))
                .collect();
            recorded_srv.lock().push(RecordedReq {
                method: method.to_string(),
                uri: uri.clone(),
                headers: hdrs,
                body: body.clone(),
            });

            if uri == "/" {
                return Response::new(full_body(
                    r#"<html><script>ytcfg.set({"VISITOR_DATA":"CgtMOCKVISITOR123"});</script></html>"#,
                ));
            }

            let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let resp_json = if uri.starts_with("/youtubei/v1/search") {
                let query = parsed.get("query").and_then(Value::as_str).unwrap_or("");
                if query.contains("live remix") {
                    json!({
                        "responseContext": { "visitorData": "CgtMOCKVISITOR123" },
                        "contents": {
                            "tabbedSearchResultsRenderer": {
                                "tabs": [{
                                    "tabRenderer": {
                                        "content": {
                                            "sectionListRenderer": {
                                                "contents": [{
                                                    "musicShelfRenderer": {
                                                        "title": { "runs": [{ "text": "Songs" }] },
                                                        "contents": [
                                                            {
                                                                "musicResponsiveListItemRenderer": {
                                                                    "playlistItemData": { "videoId": "VID_LIVE_1" },
                                                                    "flexColumns": [
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Track (Live at Wembley)" }] } } },
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Test Artist" }, { "text": "3:45" }] } } }
                                                                    ]
                                                                }
                                                            },
                                                            {
                                                                "musicResponsiveListItemRenderer": {
                                                                    "playlistItemData": { "videoId": "VID_REMIX_1" },
                                                                    "flexColumns": [
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Track (Club Remix)" }] } } },
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Test Artist" }, { "text": "4:10" }] } } }
                                                                    ]
                                                                }
                                                            },
                                                            {
                                                                "musicResponsiveListItemRenderer": {
                                                                    "playlistItemData": { "videoId": "VID_SLOWED_1" },
                                                                    "flexColumns": [
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Track (Slowed + Reverb)" }] } } },
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Test Artist" }, { "text": "4:30" }] } } }
                                                                    ]
                                                                }
                                                            },
                                                            {
                                                                "musicResponsiveListItemRenderer": {
                                                                    "playlistItemData": { "videoId": "VID_ACOUSTIC_1" },
                                                                    "flexColumns": [
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Track (Acoustic)" }] } } },
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Test Artist" }, { "text": "3:20" }] } } }
                                                                    ]
                                                                }
                                                            }
                                                        ]
                                                    }
                                                }]
                                            }
                                        }
                                    }
                                }]
                            }
                        }
                    })
                } else {
                    json!({
                        "responseContext": { "visitorData": "CgtMOCKVISITOR123" },
                        "contents": {
                            "musicShelfRenderer": {
                                "title": { "runs": [{ "text": "Songs" }] },
                                "contents": [
                                    {
                                        "musicResponsiveListItemRenderer": {
                                            "playlistItemData": { "videoId": "VID_MAIN_1" },
                                            "badges": [{ "musicInlineBadgeRenderer": { "icon": { "iconType": "MUSIC_EXPLICIT_BADGE" } } }],
                                            "thumbnail": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [{ "url": "https://i.ytimg.com/vi/VID_MAIN_1/hqdefault.jpg", "width": 480, "height": 360 }] } } },
                                            "flexColumns": [
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Nightcall" }] } } },
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Kavinsky", "navigationEndpoint": { "browseEndpoint": { "browseId": "UC_KAVINSKY" } } }, { "text": " • " }, { "text": "OutRun", "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_OUTRUN" } } }, { "text": " • " }, { "text": "4:18" }] } } }
                                            ]
                                        }
                                    }
                                ]
                            }
                        }
                    })
                }
            } else if uri.starts_with("/youtubei/v1/browse") {
                if let Some(cont) = parsed.get("continuation").and_then(Value::as_str) {
                    assert_eq!(cont, "CONT_PAGE_2");
                    json!({
                        "continuationContents": {
                            "musicPlaylistShelfContinuation": {
                                "contents": [{
                                    "musicResponsiveListItemRenderer": {
                                        "playlistItemData": { "videoId": "PL_VID_2" },
                                        "flexColumns": [
                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Second Track" }] } } },
                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Artist B" }, { "text": "2:50" }] } } }
                                        ]
                                    }
                                }]
                            }
                        }
                    })
                } else {
                    let bid = parsed.get("browseId").and_then(Value::as_str).unwrap_or("");
                    match bid {
                        "UC_KAVINSKY" => json!({
                            "header": {
                                "musicImmersiveHeaderRenderer": {
                                    "title": { "runs": [{ "text": "Kavinsky" }] },
                                    "subscriptionButton": { "subscribeButtonRenderer": { "subscriberCountText": { "runs": [{ "text": "1.2M subscribers" }] } } }
                                }
                            },
                            "contents": {
                                "musicShelfRenderer": {
                                    "contents": [{
                                        "musicResponsiveListItemRenderer": {
                                            "playlistItemData": { "videoId": "VID_MAIN_1" },
                                            "flexColumns": [
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Nightcall" }] } } },
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Kavinsky" }, { "text": "4:18" }] } } }
                                            ]
                                        }
                                    }]
                                },
                                "musicCarouselShelfRenderer": {
                                    "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": { "runs": [{ "text": "Albums" }] } } },
                                    "contents": [{
                                        "musicTwoRowItemRenderer": {
                                            "title": { "runs": [{ "text": "OutRun" }] },
                                            "subtitle": { "runs": [{ "text": "Album" }, { "text": "2013" }] },
                                            "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_OUTRUN" } }
                                        }
                                    }]
                                }
                            }
                        }),
                        "MPREb_OUTRUN" => json!({
                            "header": {
                                "musicDetailHeaderRenderer": {
                                    "title": { "runs": [{ "text": "OutRun" }] },
                                    "subtitle": { "runs": [{ "text": "Album" }, { "text": "Kavinsky", "navigationEndpoint": { "browseEndpoint": { "browseId": "UC_KAVINSKY" } } }, { "text": "2013" }] }
                                }
                            },
                            "contents": {
                                "musicShelfRenderer": {
                                    "contents": [{
                                        "musicResponsiveListItemRenderer": {
                                            "playlistItemData": { "videoId": "VID_MAIN_1" },
                                            "flexColumns": [
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Nightcall" }] } } },
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "4:18" }] } } }
                                            ]
                                        }
                                    }]
                                }
                            }
                        }),
                        "VLPL_TEST_123" | "VLLM" => json!({
                            "header": {
                                "musicDetailHeaderRenderer": {
                                    "title": { "runs": [{ "text": "Synthwave Mix" }] },
                                    "subtitle": { "runs": [{ "text": "NeXyS" }] }
                                }
                            },
                            "contents": {
                                "musicPlaylistShelfRenderer": {
                                    "continuations": [{ "nextContinuationData": { "continuation": "CONT_PAGE_2" } }],
                                    "contents": [{
                                        "musicResponsiveListItemRenderer": {
                                            "playlistItemData": { "videoId": "PL_VID_1" },
                                            "flexColumns": [
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "First Track" }] } } },
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Artist A" }, { "text": "3:05" }] } } }
                                            ]
                                        }
                                    }]
                                }
                            }
                        }),
                        "FEmusic_liked_playlists" => json!({
                            "contents": {
                                "musicShelfRenderer": {
                                    "contents": [{
                                        "musicTwoRowItemRenderer": {
                                            "title": { "runs": [{ "text": "My YT Library Playlist" }] },
                                            "subtitle": { "runs": [{ "text": "NeXyS" }] },
                                            "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPL_LIB_1" } }
                                        }
                                    }]
                                }
                            }
                        }),
                        _ => json!({}),
                    }
                }
            } else if uri.starts_with("/youtubei/v1/next") {
                json!({
                    "contents": {
                        "singleColumnMusicWatchNextResultsRenderer": {
                            "tabbedRenderer": {
                                "watchNextTabbedResultsRenderer": {
                                    "tabs": [{
                                        "tabRenderer": {
                                            "content": {
                                                "musicQueueRenderer": {
                                                    "content": {
                                                        "playlistPanelRenderer": {
                                                            "contents": [{
                                                                "playlistPanelVideoRenderer": {
                                                                    "videoId": "RADIO_VID_1",
                                                                    "title": { "runs": [{ "text": "Odd Look" }] },
                                                                    "longBylineText": { "runs": [{ "text": "Kavinsky", "navigationEndpoint": { "browseEndpoint": { "browseId": "UC_KAVINSKY" } } }] },
                                                                    "lengthText": { "runs": [{ "text": "4:50" }] }
                                                                }
                                                            }]
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }]
                                }
                            }
                        }
                    }
                })
            } else {
                json!({})
            };

            let mut resp = Response::new(full_body(resp_json.to_string()));
            resp.headers_mut().insert(
                http::header::CONTENT_TYPE,
                http::HeaderValue::from_static("application/json"),
            );
            resp
        }
    })
    .await;

    let base_url = format!("http://{addr}");
    let router = Arc::new(YtGatewayRouter::new(YtTransportConfig::default()).unwrap());
    let client = YtMusicClient::with_endpoints(router, YtEndpointConfig::with_mock_base(&base_url));

    // 1. Guest search (bootstraps visitorData from "/" HTML and attaches X-Goog-Visitor-Id)
    let search = client.search("Nightcall", YtSearchFilter::Songs).await.unwrap();
    assert_eq!(search.tracks.len(), 1);
    assert_eq!(search.tracks[0].video_id, "VID_MAIN_1");
    assert_eq!(search.tracks[0].title, "Nightcall");
    assert_eq!(search.tracks[0].duration_secs, Some(258));
    assert!(search.tracks[0].is_explicit);
    assert_eq!(client.cached_visitor_data().as_deref(), Some("CgtMOCKVISITOR123"));

    // 2. Versions lookup
    let versions = client.search_versions("Test Artist", "Track").await.unwrap();
    assert!(versions.iter().any(|t| t.category == YtTrackCategory::Live));
    assert!(versions.iter().any(|t| t.category == YtTrackCategory::Remix));
    assert!(versions.iter().any(|t| t.category == YtTrackCategory::Slowed));
    assert!(versions.iter().any(|t| t.category == YtTrackCategory::Acoustic));

    // 3. Artist, Album, Playlist URL + continuation, and Radio Next
    let artist = client.get_artist("UC_KAVINSKY").await.unwrap();
    assert_eq!(artist.name, "Kavinsky");
    assert_eq!(artist.albums.len(), 1);
    assert_eq!(artist.albums[0].artists.len(), 1);
    assert_eq!(artist.albums[0].artists[0].name, "Kavinsky");
    assert_eq!(
        artist.albums[0].artists[0].browse_id.as_deref(),
        Some("UC_KAVINSKY")
    );
    assert_eq!(artist.top_tracks.len(), 1);

    let album = client.get_album("MPREb_OUTRUN").await.unwrap();
    assert_eq!(album.title, "OutRun");
    assert_eq!(album.year, Some(2013));
    assert_eq!(album.tracks.len(), 1);

    let playlist = client
        .get_playlist("https://music.youtube.com/playlist?list=PL_TEST_123&si=xyz")
        .await
        .unwrap();
    assert_eq!(playlist.playlist_id, "PL_TEST_123");
    assert_eq!(playlist.tracks.len(), 2);
    assert_eq!(playlist.tracks[0].video_id, "PL_VID_1");
    assert_eq!(playlist.tracks[1].video_id, "PL_VID_2");

    let radio = client.get_next_radio(Some("VID_MAIN_1"), None, None).await.unwrap();
    assert_eq!(radio.len(), 1);
    assert_eq!(radio[0].video_id, "RADIO_VID_1");

    // 4. Authenticated cookie + SAPISIDHASH verification
    client.set_auth(Some(YtCookieAuth::from_cookie_str(
        "SID=abc; SAPISID=my_secret_sapisid; PREF=tz=Europe.Moscow",
    )));
    let liked = client.get_liked_songs().await.unwrap();
    assert_eq!(liked.len(), 2);
    let lib_pls = client.get_library_playlists().await.unwrap();
    assert_eq!(lib_pls.len(), 1);
    assert_eq!(lib_pls[0].playlist_id, "PL_LIB_1");

    let reqs = recorded.lock();
    assert!(reqs.iter().any(|r| {
        r.method == "POST"
            && r.uri.starts_with("/youtubei/v1/search")
            && r.body.contains("Nightcall")
            && r.headers
                .iter()
                .any(|(k, v)| k == "x-goog-visitor-id" && v == "CgtMOCKVISITOR123")
    }));
    assert!(reqs.iter().any(|r| {
        r.uri.starts_with("/youtubei/v1/browse")
            && r.headers
                .iter()
                .any(|(k, v)| k == "authorization" && v.starts_with("SAPISIDHASH "))
            && r.headers
                .iter()
                .any(|(k, v)| k == "cookie" && v.contains("SAPISID=my_secret_sapisid"))
    }));

    handle.abort();
}

#[tokio::test]
async fn native_stream_resolver_continues_past_opus_only_client_to_find_m4a() {
    let probed_clients: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let probed_srv = Arc::clone(&probed_clients);

    let (addr, handle) = spawn_test_server(move |req| {
        let probed_srv = Arc::clone(&probed_srv);
        async move {
            let (_method, _uri, _headers, body) = read_req(req).await;
            let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let client_name = parsed
                .pointer("/context/client/clientName")
                .and_then(Value::as_str)
                .unwrap_or("UNKNOWN")
                .to_string();
            probed_srv.lock().push(client_name.clone());

            let resp_json = match client_name.as_str() {
                // ANDROID_VR returns ONLY Opus (no M4A) -> resolver MUST NOT stop here!
                "ANDROID_VR" => json!({
                    "playabilityStatus": { "status": "OK" },
                    "videoDetails": { "lengthSeconds": "215" },
                    "playerConfig": { "audioConfig": { "loudnessDb": -3.2 } },
                    "streamingData": {
                        "adaptiveFormats": [
                            {
                                "itag": 251,
                                "url": "https://rr1---sn.googlevideo.com/videoplayback?itag=251&expire=1900000000",
                                "mimeType": "audio/webm; codecs=\"opus\"",
                                "bitrate": 160000,
                                "audioSampleRate": "48000",
                                "contentLength": "4300000"
                            },
                            {
                                "itag": 774,
                                "url": "https://rr1---sn.googlevideo.com/videoplayback?itag=774&expire=1900000000",
                                "mimeType": "audio/webm; codecs=\"opus\"",
                                "bitrate": 256000,
                                "audioSampleRate": "48000",
                                "contentLength": "6880000"
                            }
                        ]
                    }
                }),
                // IOS returns Symphonia-decodable M4A/AAC (141 + 140)
                "IOS" => json!({
                    "playabilityStatus": { "status": "OK" },
                    "videoDetails": { "lengthSeconds": "215" },
                    "playerConfig": { "audioConfig": { "loudnessDb": -3.2 } },
                    "streamingData": {
                        "adaptiveFormats": [
                            {
                                "itag": 140,
                                "url": "https://rr2---sn.googlevideo.com/videoplayback?itag=140&expire=1900001000",
                                "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                                "bitrate": 128000,
                                "audioSampleRate": "44100",
                                "contentLength": "3440000"
                            },
                            {
                                "itag": 141,
                                "url": "https://rr2---sn.googlevideo.com/videoplayback?itag=141&expire=1900001000",
                                "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                                "bitrate": 256000,
                                "audioSampleRate": "44100",
                                "contentLength": "6900000"
                            }
                        ]
                    }
                }),
                _ => json!({
                    "playabilityStatus": { "status": "UNPLAYABLE", "reason": "unused" }
                }),
            };

            Response::new(full_body(resp_json.to_string()))
        }
    })
    .await;

    let base_url = format!("http://{addr}");
    let router = Arc::new(YtGatewayRouter::new(YtTransportConfig::default()).unwrap());
    let resolver =
        NativeYtStreamResolver::with_endpoints(router, YtEndpointConfig::with_mock_base(&base_url));

    let resolved = resolver.resolve_streams("dQw4w9WgXcQ").await.unwrap();
    assert_eq!(
        probed_clients.lock().as_slice(),
        &["ANDROID_VR", "IOS"]
    );
    let opus = resolved.preferred_opus.expect("must retain Opus 774 from ANDROID_VR");
    assert_eq!(opus.itag, 774);
    assert_eq!(opus.client_used, InnerTubeClientKind::AndroidVr);

    let m4a = resolved.preferred_m4a.expect("must find M4A 141 from IOS");
    assert_eq!(m4a.itag, 141);
    assert_eq!(m4a.client_used, InnerTubeClientKind::Ios);
    assert_eq!(m4a.content_length, Some(6_900_000));
    assert_eq!(m4a.sample_rate_hz, Some(44_100));
    assert_eq!(m4a.expires_at_unix, 1_900_001_000);
    assert_eq!(m4a.loudness_db, Some(-3.2));
    assert!((m4a.r128_lufs().unwrap() - (-17.2)).abs() < 0.01);
    assert_eq!(resolved.duration_secs, Some(215));

    handle.abort();
}

#[tokio::test]
async fn proxy_routing_sends_requests_through_configured_proxy() {
    let proxy_hits = Arc::new(AtomicUsize::new(0));
    let proxy_hits_srv = Arc::clone(&proxy_hits);

    let (proxy_addr, proxy_handle) = spawn_test_server(move |req| {
        let proxy_hits_srv = Arc::clone(&proxy_hits_srv);
        async move {
            proxy_hits_srv.fetch_add(1, Ordering::SeqCst);
            let (_method, uri, _headers, _body) = read_req(req).await;
            let body = if uri.contains("visitor_id") {
                json!({ "responseContext": { "visitorData": "PROXY_VIS" } }).to_string()
            } else if uri.contains("/search") {
                json!({
                    "contents": {
                        "musicShelfRenderer": {
                            "contents": [{
                                "musicResponsiveListItemRenderer": {
                                    "playlistItemData": { "videoId": "PROXIED_VID" },
                                    "flexColumns": [
                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Proxied Song" }] } } },
                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Proxy Band" }, { "text": "2:00" }] } } }
                                    ]
                                }
                            }]
                        }
                    }
                })
                .to_string()
            } else {
                "{}".to_string()
            };
            Response::new(full_body(body))
        }
    })
    .await;

    let router = Arc::new(
        YtGatewayRouter::new(YtTransportConfig {
            proxy_url: Some(format!("http://{proxy_addr}")),
            use_lan_gateway: false,
            ..Default::default()
        })
        .unwrap(),
    );
    assert!(matches!(router.status(), YtTransportStatus::HttpProxy { .. }));

    let client = YtMusicClient::with_endpoints(
        router,
        YtEndpointConfig::with_mock_base("http://music.youtube.com"),
    );
    client.set_visitor_data(Some("PROXY_VIS".to_string()));
    let res = client.search("proxy test", YtSearchFilter::Songs).await.unwrap();
    assert_eq!(res.tracks.len(), 1);
    assert_eq!(res.tracks[0].video_id, "PROXIED_VID");
    assert!(proxy_hits.load(Ordering::SeqCst) >= 1);

    proxy_handle.abort();
}

#[tokio::test]
async fn lan_gateway_hkdf_auth_strict_allowlist_zero_token_leak_and_streaming() {
    let upstream_reqs: Arc<Mutex<Vec<RecordedReq>>> = Arc::new(Mutex::new(Vec::new()));
    let upstream_reqs_srv = Arc::clone(&upstream_reqs);

    let (upstream_addr, upstream_handle) = spawn_test_server(move |req| {
        let upstream_reqs_srv = Arc::clone(&upstream_reqs_srv);
        async move {
            let (method, uri, headers, body) = read_req(req).await;
            let hdrs: Vec<(String, String)> = headers
                .iter()
                .filter_map(|(k, v)| v.to_str().ok().map(|vs| (k.as_str().to_string(), vs.to_string())))
                .collect();
            upstream_reqs_srv.lock().push(RecordedReq {
                method: method.to_string(),
                uri,
                headers: hdrs,
                body,
            });

            let chunks = vec![
                Ok::<_, std::io::Error>(Frame::data(Bytes::from_static(b"chunk-1|"))),
                Ok(Frame::data(Bytes::from_static(b"chunk-2|"))),
                Ok(Frame::data(Bytes::from_static(b"chunk-3"))),
            ];
            let body: TestBody = StreamBody::new(stream::iter(chunks)).boxed_unsync();
            let mut resp = Response::new(body);
            *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
            resp.headers_mut().insert(
                http::header::CONTENT_TYPE,
                http::HeaderValue::from_static("audio/mp4"),
            );
            resp.headers_mut().insert(
                http::header::CONTENT_RANGE,
                http::HeaderValue::from_static("bytes 0-21/22"),
            );
            resp.headers_mut().insert(
                http::header::ACCEPT_RANGES,
                http::HeaderValue::from_static("bytes"),
            );
            resp
        }
    })
    .await;

    let group_key = [0x42u8; 32];
    let expected_token = derive_yt_gateway_token(&group_key).unwrap();

    let mut cfg = YtLanGatewayConfig::new(0, group_key);
    cfg.bind_ip = "127.0.0.1".parse().unwrap();
    cfg.upstream_override_for_tests = Some(format!("http://{upstream_addr}"));
    let server = YtLanGatewayServer::start(cfg).await.unwrap();
    let gw_base = format!("http://{}", server.bound_addr());

    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. Missing or wrong HKDF Bearer token -> 401 Unauthorized
    let no_auth = http
        .get(format!("{gw_base}/yt/proxy?url=https%3A%2F%2Fmusic.youtube.com%2F"))
        .send()
        .await
        .unwrap();
    assert_eq!(no_auth.status(), StatusCode::UNAUTHORIZED);

    let bad_auth = http
        .get(format!("{gw_base}/yt/proxy?url=https%3A%2F%2Fmusic.youtube.com%2F"))
        .header("Authorization", "Bearer wrong-token")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_auth.status(), StatusCode::UNAUTHORIZED);

    // 2. Non-YT hosts / IP literals / http:// / userinfo / non-443 -> 403 Forbidden (never hits upstream!)
    for forbidden_url in [
        "https://example.com/secret",
        "https://127.0.0.1/admin",
        "https://[::1]/admin",
        "https://169.254.169.254/latest/meta-data",
        "https://evil-googlevideo.com/videoplayback",
        "http://music.youtube.com/insecure",
        "https://user:pass@music.youtube.com/creds",
        "https://music.youtube.com:8443/altport",
    ] {
        let encoded: String = url::form_urlencoded::byte_serialize(forbidden_url.as_bytes()).collect();
        let resp = http
            .get(format!("{gw_base}/yt/proxy?url={encoded}"))
            .header("Authorization", format!("Bearer {}", expected_token.as_str()))
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "expected 403 Forbidden for {forbidden_url}"
        );
    }
    assert_eq!(
        upstream_reqs.lock().len(),
        0,
        "forbidden requests must NEVER touch upstream"
    );

    // 3. Valid YT audio stream request: streams chunks, strips HKDF token, sanitizes headers
    let valid_target = "https://rr1---sn.googlevideo.com/videoplayback?itag=141";
    let encoded_valid: String = url::form_urlencoded::byte_serialize(valid_target.as_bytes()).collect();
    let yt_bundle = serde_json::to_string(&vec![
        ("X-Goog-Visitor-Id", "VIS_SAFE"),
        ("Authorization", "SAPISIDHASH 123_abc"),
        ("Connection", "close"),
        ("Host", "evil.attacker.example"),
        ("X-Injected", "bad\r\nheader"),
    ])
    .unwrap();

    let ok_resp = http
        .get(format!("{gw_base}/yt/proxy?url={encoded_valid}"))
        .header("Authorization", format!("Bearer {}", expected_token.as_str()))
        .header("Range", "bytes=0-21")
        .header("X-Noctune-Yt-Headers", yt_bundle)
        .send()
        .await
        .unwrap();

    assert_eq!(ok_resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        ok_resp.headers().get("content-range").and_then(|v| v.to_str().ok()),
        Some("bytes 0-21/22")
    );
    let body_bytes = ok_resp.bytes().await.unwrap();
    assert_eq!(body_bytes.as_ref(), b"chunk-1|chunk-2|chunk-3");

    // Verify ZERO HKDF token leak and strict header sanitization
    {
        let recorded = upstream_reqs.lock();
        assert_eq!(recorded.len(), 1);
        let up = &recorded[0];
        assert_eq!(up.method, "GET");
        assert!(up.body.is_empty());
        assert!(up.uri.starts_with("/videoplayback?itag=141"));
        assert!(
            !up.headers.iter().any(|(_, v)| v.contains(expected_token.as_str())),
            "HKDF Bearer token must NEVER leak to upstream!"
        );
        assert!(
            up.headers
                .iter()
                .any(|(k, v)| k == "authorization" && v == "SAPISIDHASH 123_abc")
        );
        assert!(
            up.headers
                .iter()
                .any(|(k, v)| k == "x-goog-visitor-id" && v == "VIS_SAFE")
        );
        assert!(
            up.headers
                .iter()
                .any(|(k, v)| k == "range" && v == "bytes=0-21")
        );
        assert!(
            !up.headers
                .iter()
                .any(|(k, v)| k == "host" && v == "evil.attacker.example")
        );
        assert!(!up.headers.iter().any(|(k, _)| k == "x-injected"));
    }

    // 4. Key rotation invalidates old token and accepts new token
    let new_key = [0x99u8; 32];
    server.update_group_key(&new_key).unwrap();
    let new_token = derive_yt_gateway_token(&new_key).unwrap();

    let stale_resp = http
        .get(format!("{gw_base}/yt/proxy?url={encoded_valid}"))
        .header("Authorization", format!("Bearer {}", expected_token.as_str()))
        .send()
        .await
        .unwrap();
    assert_eq!(stale_resp.status(), StatusCode::UNAUTHORIZED);

    let rotated_resp = http
        .get(format!("{gw_base}/yt/proxy?url={encoded_valid}"))
        .header("Authorization", format!("Bearer {}", new_token.as_str()))
        .send()
        .await
        .unwrap();
    assert_eq!(rotated_resp.status(), StatusCode::PARTIAL_CONTENT);

    server.shutdown().await;
    upstream_handle.abort();
}

#[tokio::test]
async fn gateway_router_failover_speaker_preference_and_unreachable_cache() {
    // Verify 500..=600ms timeout clamping
    assert_eq!(
        YtTransportConfig {
            probe_timeout_ms: 100,
            ..Default::default()
        }
        .clamped_probe_timeout(),
        Duration::from_millis(500)
    );
    assert_eq!(
        YtTransportConfig {
            probe_timeout_ms: 1500,
            ..Default::default()
        }
        .clamped_probe_timeout(),
        Duration::from_millis(600)
    );
    assert_eq!(
        YtTransportConfig::default().clamped_probe_timeout(),
        Duration::from_millis(550)
    );

    // Bind two live TCP listeners for Desktop and Speaker, plus an unused closed port
    let desktop_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let desktop_addr = desktop_listener.local_addr().unwrap();

    let speaker_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let speaker_addr = speaker_listener.local_addr().unwrap();

    let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_addr = dead_listener.local_addr().unwrap();
    drop(dead_listener);

    let group_key = [0x11u8; 32];
    let router = YtGatewayRouter::new(YtTransportConfig {
        proxy_url: None,
        use_lan_gateway: true,
        lan_peers: vec![
            // Dead speaker first, live desktop second, live speaker last
            YtLanPeer {
                device_id: "speaker-dead".into(),
                device_name: "Dead Speaker".into(),
                device_kind: YtPeerKind::Speaker,
                lan_addrs: vec![dead_addr.to_string()],
                healthy: true,
                egress: "direct".into(),
            },
            YtLanPeer {
                device_id: "desktop-1".into(),
                device_name: "Gaming PC".into(),
                device_kind: YtPeerKind::Desktop,
                lan_addrs: vec![desktop_addr.to_string()],
                healthy: true,
                egress: "socks5h".into(),
            },
            YtLanPeer {
                device_id: "speaker-live".into(),
                device_name: "Living Room Speaker".into(),
                device_kind: YtPeerKind::Speaker,
                lan_addrs: vec![speaker_addr.to_string()],
                healthy: true,
                egress: "socks5h".into(),
            },
        ],
        probe_timeout_ms: 550,
        connectivity_check_url: None,
    })
    .unwrap();
    router.set_group_key(Some(group_key));

    // Dead speaker is skipped and cached; Speaker ("speaker-live") is strictly preferred over Desktop!
    let t0 = Instant::now();
    let routed = router
        .route_request("https://music.youtube.com/youtubei/v1/search", &[])
        .await
        .unwrap();
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_millis(1200),
        "failover took too long: {elapsed:?}"
    );
    assert!(routed.via_lan_gateway);
    assert_eq!(
        routed.status,
        YtTransportStatus::LanGateway {
            device_id: "speaker-live".into(),
            device_name: "Living Room Speaker".into(),
        }
    );
    assert_eq!(routed.lan_peer_used.as_ref().map(|(id, _)| id.as_str()), Some("speaker-live"));
    assert_eq!(router.unreachable_cache_len(), 1);

    // Network generation bump invalidates unreachable cache
    router.bump_network_generation();
    assert_eq!(router.unreachable_cache_len(), 0);

    // Local proxy strictly overrides LAN gateway
    router
        .update_config(YtTransportConfig {
            proxy_url: Some("socks5://127.0.0.1:1080".into()),
            use_lan_gateway: true,
            lan_peers: vec![YtLanPeer {
                device_id: "speaker-live".into(),
                device_name: "Living Room Speaker".into(),
                device_kind: YtPeerKind::Speaker,
                lan_addrs: vec![speaker_addr.to_string()],
                healthy: true,
                egress: "socks5h".into(),
            }],
            probe_timeout_ms: 550,
            connectivity_check_url: None,
        })
        .unwrap();
    let proxy_routed = router
        .route_request("https://music.youtube.com/youtubei/v1/search", &[])
        .await
        .unwrap();
    assert!(!proxy_routed.via_lan_gateway);
    assert!(matches!(proxy_routed.status, YtTransportStatus::Socks5 { .. }));

    drop(desktop_listener);
    drop(speaker_listener);
}

#[tokio::test]
async fn lan_gateway_blocks_ssrf_via_http_redirect() {
    let forbidden_hits = Arc::new(AtomicUsize::new(0));
    let forbidden_hits_srv = Arc::clone(&forbidden_hits);

    let (forbidden_addr, forbidden_handle) = spawn_test_server(move |_req| {
        let forbidden_hits_srv = Arc::clone(&forbidden_hits_srv);
        async move {
            forbidden_hits_srv.fetch_add(1, Ordering::SeqCst);
            Response::new(full_body("SSRF_REACHED"))
        }
    })
    .await;

    let (upstream_addr, upstream_handle) = spawn_test_server(move |req| async move {
        let (_method, uri, _headers, _body) = read_req(req).await;
        let location = if uri.starts_with("/redirect-loopback") {
            format!("http://{forbidden_addr}/secret")
        } else if uri.starts_with("/redirect-metadata") {
            "http://169.254.169.254/latest/meta-data".to_string()
        } else if uri.starts_with("/redirect-http-yt") {
            "http://music.youtube.com/insecure".to_string()
        } else {
            "https://evil.example.com/pwn".to_string()
        };
        let mut resp = Response::new(full_body("redirecting"));
        *resp.status_mut() = StatusCode::FOUND;
        if let Ok(val) = http::HeaderValue::from_str(&location) {
            resp.headers_mut().insert(http::header::LOCATION, val);
        }
        resp
    })
    .await;

    let group_key = [0x55u8; 32];
    let token = derive_yt_gateway_token(&group_key).unwrap();
    let mut cfg = YtLanGatewayConfig::new(0, group_key);
    cfg.bind_ip = "127.0.0.1".parse().unwrap();
    cfg.upstream_override_for_tests = Some(format!("http://{upstream_addr}"));
    let server = YtLanGatewayServer::start(cfg).await.unwrap();
    let gw_base = format!("http://{}", server.bound_addr());
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    for path in [
        "/redirect-loopback",
        "/redirect-metadata",
        "/redirect-http-yt",
        "/redirect-evil",
    ] {
        let target = format!("https://music.youtube.com{path}");
        let encoded: String = url::form_urlencoded::byte_serialize(target.as_bytes()).collect();
        let resp = http
            .get(format!("{gw_base}/yt/proxy?url={encoded}"))
            .header("Authorization", format!("Bearer {}", token.as_str()))
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::FORBIDDEN,
            "redirect from {path} must be blocked with 403 Forbidden"
        );
    }

    assert_eq!(
        forbidden_hits.load(Ordering::SeqCst),
        0,
        "redirect target on loopback must NEVER be contacted"
    );

    server.shutdown().await;
    upstream_handle.abort();
    forbidden_handle.abort();
}

#[tokio::test]
async fn ytmusic_client_post_through_lan_gateway_forwards_x_goog_authuser_and_hides_hkdf_token() {
    let recorded: Arc<Mutex<Vec<RecordedReq>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded_srv = Arc::clone(&recorded);

    let (upstream_addr, upstream_handle) = spawn_test_server(move |req| {
        let recorded_srv = Arc::clone(&recorded_srv);
        async move {
            let (method, uri, headers, body) = read_req(req).await;
            let hdrs: Vec<(String, String)> = headers
                .iter()
                .filter_map(|(k, v)| {
                    v.to_str()
                        .ok()
                        .map(|vs| (k.as_str().to_string(), vs.to_string()))
                })
                .collect();
            recorded_srv.lock().push(RecordedReq {
                method: method.to_string(),
                uri,
                headers: hdrs,
                body,
            });

            let resp_json = json!({
                "contents": {
                    "musicShelfRenderer": {
                        "contents": [{
                            "musicResponsiveListItemRenderer": {
                                "playlistItemData": { "videoId": "GW_POST_VID" },
                                "flexColumns": [
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Gateway Track" }] } } },
                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "LAN Artist" }, { "text": "3:15" }] } } }
                                ]
                            }
                        }]
                    }
                }
            });
            let mut resp = Response::new(full_body(resp_json.to_string()));
            resp.headers_mut().insert(
                http::header::CONTENT_TYPE,
                http::HeaderValue::from_static("application/json"),
            );
            resp
        }
    })
    .await;

    let group_key = [0x77u8; 32];
    let hkdf_token = derive_yt_gateway_token(&group_key).unwrap();
    let mut cfg = YtLanGatewayConfig::new(0, group_key);
    cfg.bind_ip = "127.0.0.1".parse().unwrap();
    cfg.upstream_override_for_tests = Some(format!("http://{upstream_addr}"));
    let server = YtLanGatewayServer::start(cfg).await.unwrap();

    let router = Arc::new(
        YtGatewayRouter::new(YtTransportConfig {
            proxy_url: None,
            use_lan_gateway: true,
            lan_peers: vec![YtLanPeer {
                device_id: "speaker-gw".into(),
                device_name: "Studio Speaker".into(),
                device_kind: YtPeerKind::Speaker,
                lan_addrs: vec![server.bound_addr().to_string()],
                healthy: true,
                egress: "socks5h".into(),
            }],
            probe_timeout_ms: 550,
            connectivity_check_url: None,
        })
        .unwrap(),
    );
    router.set_group_key(Some(group_key));

    let client = YtMusicClient::new(Arc::clone(&router));
    client.set_visitor_data(Some("VIS_GW_POST".into()));
    client.set_auth(Some(YtCookieAuth::from_cookie_str(
        "SID=abc; SAPISID=gw_secret_sid",
    )));

    let res = client
        .search("gateway post test", YtSearchFilter::Songs)
        .await
        .unwrap();
    assert_eq!(res.tracks.len(), 1);
    assert_eq!(res.tracks[0].video_id, "GW_POST_VID");
    assert_eq!(
        router.status(),
        YtTransportStatus::LanGateway {
            device_id: "speaker-gw".into(),
            device_name: "Studio Speaker".into(),
        }
    );

    {
        let reqs = recorded.lock();
        assert_eq!(reqs.len(), 1);
        let up = &reqs[0];
        assert_eq!(up.method, "POST");
        assert!(up.uri.starts_with("/youtubei/v1/search"));
        assert!(up.body.contains("gateway post test"));
        assert!(
            !up.headers
                .iter()
                .any(|(_, v)| v.contains(hkdf_token.as_str())),
            "HKDF Bearer token must NEVER leak to InnerTube upstream"
        );
        assert!(
            up.headers
                .iter()
                .any(|(k, v)| k == "x-goog-authuser" && v == "0")
        );
        assert!(
            up.headers
                .iter()
                .any(|(k, v)| k == "authorization" && v.starts_with("SAPISIDHASH "))
        );
        assert!(
            up.headers
                .iter()
                .any(|(k, v)| k == "cookie" && v.contains("SAPISID=gw_secret_sid"))
        );
        assert!(
            up.headers
                .iter()
                .any(|(k, v)| k == "x-goog-visitor-id" && v == "VIS_GW_POST")
        );
    }

    // Disconnecting / clearing group key resets stale LanGateway status back to Direct
    router.set_group_key(None);
    assert_eq!(router.status(), YtTransportStatus::Direct);

    server.shutdown().await;
    upstream_handle.abort();
}

#[tokio::test]
async fn lan_gateway_http_error_failover_past_five_peers_to_direct_and_check_connectivity() {
    let mut bad_addrs = Vec::new();
    let mut bad_handles = Vec::new();
    for idx in 0..5 {
        let (addr, handle) = spawn_test_server(move |_req| async move {
            let mut resp = Response::new(full_body("bad gateway"));
            *resp.status_mut() = if idx % 2 == 0 {
                StatusCode::BAD_GATEWAY
            } else {
                StatusCode::UNAUTHORIZED
            };
            resp
        })
        .await;
        bad_addrs.push(addr);
        bad_handles.push(handle);
    }

    let (direct_addr, direct_handle) =
        spawn_test_server(move |_req| async move { Response::new(full_body("DIRECT_OK")) }).await;

    let peers: Vec<YtLanPeer> = bad_addrs
        .iter()
        .enumerate()
        .map(|(idx, addr)| YtLanPeer {
            device_id: format!("bad-gw-{idx}"),
            device_name: format!("Bad GW {idx}"),
            device_kind: YtPeerKind::Speaker,
            lan_addrs: vec![addr.to_string()],
            healthy: true,
            egress: "direct".into(),
        })
        .collect();

    let router = YtGatewayRouter::new(YtTransportConfig {
        proxy_url: None,
        use_lan_gateway: true,
        lan_peers: peers,
        probe_timeout_ms: 550,
        connectivity_check_url: Some(format!("http://{direct_addr}/generate_204")),
    })
    .unwrap();
    router.set_group_key(Some([0x33u8; 32]));

    // 1. send_routed fails over across all 5 failing LAN gateways to Direct (proving no 0..4 cap)
    let resp = router
        .send_routed(Method::GET, &format!("http://{direct_addr}/ok"), &[], None)
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.bytes().await.unwrap().as_ref(), b"DIRECT_OK");
    assert_eq!(router.unreachable_cache_len(), 5);
    assert_eq!(router.status(), YtTransportStatus::Direct);

    // 2. check_connectivity also fails over unhealthy LAN peers to Direct cleanly
    router.clear_unreachable_cache();
    let status = router.check_connectivity().await;
    assert_eq!(status, YtTransportStatus::Direct);
    assert_eq!(router.unreachable_cache_len(), 5);

    for h in bad_handles {
        h.abort();
    }
    direct_handle.abort();
}

#[tokio::test]
async fn native_stream_resolver_preserves_login_required_over_web_remix_unplayable() {
    let (addr, handle) = spawn_test_server(|req| async move {
        let (_method, _uri, _headers, body) = read_req(req).await;
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        let client_name = parsed
            .pointer("/context/client/clientName")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let resp_json = if client_name == "WEB_REMIX" {
            json!({
                "playabilityStatus": {
                    "status": "UNPLAYABLE",
                    "reason": "The page needs to be reloaded."
                }
            })
        } else {
            json!({
                "playabilityStatus": {
                    "status": "LOGIN_REQUIRED",
                    "reason": "Sign in to confirm you're not a bot"
                }
            })
        };
        Response::new(full_body(resp_json.to_string()))
    })
    .await;

    let router = Arc::new(YtGatewayRouter::new(YtTransportConfig::default()).unwrap());
    let endpoints = YtEndpointConfig::with_mock_base(format!("http://{addr}"));
    let resolver = NativeYtStreamResolver::with_endpoints(router, endpoints);

    let err = resolver
        .resolve_streams("BV2ONkNfUP0")
        .await
        .expect_err("all clients fail");
    let msg = err.to_string();
    assert!(
        msg.contains("LOGIN_REQUIRED"),
        "expected LOGIN_REQUIRED to be preserved over WEB_REMIX UNPLAYABLE, got: {msg}"
    );
    handle.abort();
}

#[tokio::test]
async fn innertube_home_shelves_lyrics_like_status_and_library_endpoints() {
    let recorded: Arc<Mutex<Vec<RecordedReq>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded_srv = Arc::clone(&recorded);

    let (addr, handle) = spawn_test_server(move |req| {
        let recorded_srv = Arc::clone(&recorded_srv);
        async move {
            let (method, uri, headers, body) = read_req(req).await;
            let hdrs: Vec<(String, String)> = headers
                .iter()
                .filter_map(|(k, v)| {
                    v.to_str()
                        .ok()
                        .map(|vs| (k.as_str().to_string(), vs.to_string()))
                })
                .collect();
            recorded_srv.lock().push(RecordedReq {
                method: method.to_string(),
                uri: uri.clone(),
                headers: hdrs,
                body: body.clone(),
            });

            if uri == "/" {
                return Response::new(full_body(
                    r#"<html><script>ytcfg.set({"VISITOR_DATA":"CgtHOMEVISITOR999"});</script></html>"#,
                ));
            }

            let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let resp_json = if uri.starts_with("/youtubei/v1/browse") {
                let bid = parsed.get("browseId").and_then(Value::as_str).unwrap_or("");
                match bid {
                    "FEmusic_home" => json!({
                        "responseContext": { "visitorData": "CgtHOMEVISITOR999" },
                        "contents": {
                            "singleColumnBrowseResultsRenderer": {
                                "tabs": [{
                                    "tabRenderer": {
                                        "content": {
                                            "sectionListRenderer": {
                                                "contents": [
                                                    {
                                                        "musicCarouselShelfRenderer": {
                                                            "header": {
                                                                "musicCarouselShelfBasicHeaderRenderer": {
                                                                    "title": { "runs": [{ "text": "Quick picks" }] }
                                                                }
                                                            },
                                                            "contents": [{
                                                                "musicTwoRowItemRenderer": {
                                                                    "title": { "runs": [{ "text": "Blinding Lights" }] },
                                                                    "subtitle": {
                                                                        "runs": [
                                                                            {
                                                                                "text": "The Weeknd",
                                                                                "navigationEndpoint": {
                                                                                    "browseEndpoint": { "browseId": "UC_WEEKND" }
                                                                                }
                                                                            },
                                                                            { "text": " • " },
                                                                            { "text": "3:20" }
                                                                        ]
                                                                    },
                                                                    "navigationEndpoint": {
                                                                        "watchEndpoint": { "videoId": "HOME_VID_1" }
                                                                    },
                                                                    "thumbnailRenderer": {
                                                                        "musicThumbnailRenderer": {
                                                                            "thumbnail": {
                                                                                "thumbnails": [{
                                                                                    "url": "https://lh3.googleusercontent.com/home-track",
                                                                                    "width": 544,
                                                                                    "height": 544
                                                                                }]
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }]
                                                        }
                                                    },
                                                    {
                                                        "musicCarouselShelfRenderer": {
                                                            "header": {
                                                                "musicCarouselShelfBasicHeaderRenderer": {
                                                                    "title": { "runs": [{ "text": "New albums" }] }
                                                                }
                                                            },
                                                            "contents": [{
                                                                "musicTwoRowItemRenderer": {
                                                                    "title": { "runs": [{ "text": "After Hours" }] },
                                                                    "subtitle": {
                                                                        "runs": [
                                                                            { "text": "Album" },
                                                                            { "text": " • " },
                                                                            {
                                                                                "text": "The Weeknd",
                                                                                "navigationEndpoint": {
                                                                                    "browseEndpoint": { "browseId": "UC_WEEKND" }
                                                                                }
                                                                            },
                                                                            { "text": " • " },
                                                                            { "text": "2020" }
                                                                        ]
                                                                    },
                                                                    "navigationEndpoint": {
                                                                        "browseEndpoint": { "browseId": "MPREb_AFTERHOURS" }
                                                                    },
                                                                    "thumbnailRenderer": {
                                                                        "musicThumbnailRenderer": {
                                                                            "thumbnail": {
                                                                                "thumbnails": [{
                                                                                    "url": "https://lh3.googleusercontent.com/home-album",
                                                                                    "width": 544,
                                                                                    "height": 544
                                                                                }]
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }]
                                                        }
                                                    },
                                                    {
                                                        "musicCarouselShelfRenderer": {
                                                            "header": {
                                                                "musicCarouselShelfBasicHeaderRenderer": {
                                                                    "title": { "runs": [{ "text": "Curated mixes" }] }
                                                                }
                                                            },
                                                            "contents": [{
                                                                "musicTwoRowItemRenderer": {
                                                                    "title": { "runs": [{ "text": "Synthwave Essentials" }] },
                                                                    "subtitle": { "runs": [{ "text": "YouTube Music" }] },
                                                                    "navigationEndpoint": {
                                                                        "browseEndpoint": { "browseId": "VLPL_SYNTH_2026" }
                                                                    },
                                                                    "thumbnailRenderer": {
                                                                        "musicThumbnailRenderer": {
                                                                            "thumbnail": {
                                                                                "thumbnails": [{
                                                                                    "url": "https://lh3.googleusercontent.com/home-playlist",
                                                                                    "width": 544,
                                                                                    "height": 544
                                                                                }]
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }]
                                                        }
                                                    },
                                                    {
                                                        "musicCarouselShelfRenderer": {
                                                            "header": {
                                                                "musicCarouselShelfBasicHeaderRenderer": {
                                                                    "title": { "runs": [{ "text": "Recommended artists" }] }
                                                                }
                                                            },
                                                            "contents": [{
                                                                "musicTwoRowItemRenderer": {
                                                                    "title": { "runs": [{ "text": "Kavinsky" }] },
                                                                    "subtitle": { "runs": [{ "text": "1.4M subscribers" }] },
                                                                    "navigationEndpoint": {
                                                                        "browseEndpoint": { "browseId": "UC_ARTIST_99" }
                                                                    },
                                                                    "thumbnailRenderer": {
                                                                        "musicThumbnailRenderer": {
                                                                            "thumbnail": {
                                                                                "thumbnails": [{
                                                                                    "url": "https://lh3.googleusercontent.com/home-artist",
                                                                                    "width": 544,
                                                                                    "height": 544
                                                                                }]
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }]
                                                        }
                                                    }
                                                ]
                                            }
                                        }
                                    }
                                }]
                            }
                        }
                    }),
                    "MPLYt_12345" => json!({
                        "contents": {
                            "sectionListRenderer": {
                                "contents": [{
                                    "musicDescriptionShelfRenderer": {
                                        "description": {
                                            "runs": [{ "text": "Verse 1 line 1\nVerse 1 line 2\n\nChorus line" }]
                                        },
                                        "footer": {
                                            "runs": [{ "text": "Source: LyricFind" }]
                                        }
                                    }
                                }]
                            }
                        }
                    }),
                    "FEmusic_liked_albums" => json!({
                        "contents": {
                            "musicShelfRenderer": {
                                "contents": [
                                    {
                                        "musicTwoRowItemRenderer": {
                                            "title": { "runs": [{ "text": "Discovery" }] },
                                            "subtitle": {
                                                "runs": [
                                                    { "text": "Album" },
                                                    { "text": " • " },
                                                    {
                                                        "text": "Daft Punk",
                                                        "navigationEndpoint": {
                                                            "browseEndpoint": { "browseId": "UC_DAFT" }
                                                        }
                                                    },
                                                    { "text": " • " },
                                                    { "text": "2001" }
                                                ]
                                            },
                                            "navigationEndpoint": {
                                                "browseEndpoint": { "browseId": "MPREb_LIB_1" }
                                            }
                                        }
                                    },
                                    {
                                        "musicResponsiveListItemRenderer": {
                                            "navigationEndpoint": {
                                                "browseEndpoint": { "browseId": "MPREb_LIB_2" }
                                            },
                                            "flexColumns": [
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Random Access Memories" }] } } },
                                                {
                                                    "musicResponsiveListItemFlexColumnRenderer": {
                                                        "text": {
                                                            "runs": [
                                                                { "text": "Album" },
                                                                { "text": " • " },
                                                                {
                                                                    "text": "Daft Punk",
                                                                    "navigationEndpoint": {
                                                                        "browseEndpoint": { "browseId": "UC_DAFT" }
                                                                    }
                                                                },
                                                                { "text": " • " },
                                                                { "text": "2013" }
                                                            ]
                                                        }
                                                    }
                                                }
                                            ]
                                        }
                                    }
                                ]
                            }
                        }
                    }),
                    "FEmusic_library_corpus_track_artists" => json!({
                        "contents": {
                            "musicShelfRenderer": {
                                "contents": [
                                    {
                                        "musicResponsiveListItemRenderer": {
                                            "navigationEndpoint": {
                                                "browseEndpoint": { "browseId": "UC_LIB_ART_1" }
                                            },
                                            "flexColumns": [
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Daft Punk" }] } } },
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "18 songs" }] } } }
                                            ]
                                        }
                                    },
                                    {
                                        "musicTwoRowItemRenderer": {
                                            "title": { "runs": [{ "text": "Justice" }] },
                                            "subtitle": { "runs": [{ "text": "900K subscribers" }] },
                                            "navigationEndpoint": {
                                                "browseEndpoint": { "browseId": "UC_LIB_ART_2" }
                                            }
                                        }
                                    }
                                ]
                            }
                        }
                    }),
                    _ => json!({}),
                }
            } else if uri.starts_with("/youtubei/v1/next") {
                let vid = parsed.get("videoId").and_then(Value::as_str).unwrap_or("");
                if vid == "vid123" {
                    json!({
                        "contents": {
                            "singleColumnMusicWatchNextResultsRenderer": {
                                "tabbedRenderer": {
                                    "watchNextTabbedResultsRenderer": {
                                        "tabs": [
                                            { "tabRenderer": { "title": "Up next" } },
                                            {
                                                "tabRenderer": {
                                                    "title": "Lyrics",
                                                    "endpoint": {
                                                        "browseEndpoint": { "browseId": "MPLYt_12345" }
                                                    }
                                                }
                                            }
                                        ]
                                    }
                                }
                            }
                        }
                    })
                } else {
                    json!({
                        "contents": {
                            "singleColumnMusicWatchNextResultsRenderer": {
                                "tabbedRenderer": {
                                    "watchNextTabbedResultsRenderer": {
                                        "tabs": [
                                            { "tabRenderer": { "title": "Up next" } },
                                            { "tabRenderer": { "title": "Related" } }
                                        ]
                                    }
                                }
                            }
                        }
                    })
                }
            } else if uri.starts_with("/youtubei/v1/like/") {
                json!({ "status": "STATUS_SUCCEEDED" })
            } else {
                json!({})
            };

            let mut resp = Response::new(full_body(resp_json.to_string()));
            resp.headers_mut().insert(
                http::header::CONTENT_TYPE,
                http::HeaderValue::from_static("application/json"),
            );
            resp
        }
    })
    .await;

    let base_url = format!("http://{addr}");
    let router = Arc::new(
        YtGatewayRouter::new(YtTransportConfig::default()).expect("create yt gateway router"),
    );
    let client = YtMusicClient::with_endpoints(router, YtEndpointConfig::with_mock_base(&base_url));

    // 1. FEmusic_home shelves: Track, Album, Playlist, and Artist carousels
    let shelves = client.get_home_shelves().await.expect("get_home_shelves");
    assert_eq!(shelves.len(), 4);

    assert_eq!(shelves[0].title, "Quick picks");
    assert_eq!(shelves[0].items.len(), 1);
    match &shelves[0].items[0] {
        YtHomeItem::Track(tr) => {
            assert_eq!(tr.video_id, "HOME_VID_1");
            assert_eq!(tr.title, "Blinding Lights");
            assert_eq!(tr.duration_secs, Some(200));
            assert_eq!(tr.artists.len(), 1);
            assert_eq!(tr.artists[0].name, "The Weeknd");
            assert_eq!(tr.artists[0].browse_id.as_deref(), Some("UC_WEEKND"));
            assert_eq!(
                tr.cover_url.as_deref(),
                Some("https://lh3.googleusercontent.com/home-track")
            );
        }
        other => panic!("expected YtHomeItem::Track, got {other:?}"),
    }

    assert_eq!(shelves[1].title, "New albums");
    assert_eq!(shelves[1].items.len(), 1);
    match &shelves[1].items[0] {
        YtHomeItem::Album(alb) => {
            assert_eq!(alb.browse_id, "MPREb_AFTERHOURS");
            assert_eq!(alb.title, "After Hours");
            assert_eq!(alb.year, Some(2020));
            assert_eq!(alb.album_type.as_deref(), Some("album"));
            assert_eq!(alb.artists.len(), 1);
            assert_eq!(alb.artists[0].name, "The Weeknd");
            assert_eq!(alb.artists[0].browse_id.as_deref(), Some("UC_WEEKND"));
        }
        other => panic!("expected YtHomeItem::Album, got {other:?}"),
    }

    assert_eq!(shelves[2].title, "Curated mixes");
    assert_eq!(shelves[2].items.len(), 1);
    match &shelves[2].items[0] {
        YtHomeItem::Playlist(pl) => {
            assert_eq!(pl.browse_id, "VLPL_SYNTH_2026");
            assert_eq!(pl.playlist_id, "PL_SYNTH_2026");
            assert_eq!(pl.title, "Synthwave Essentials");
            assert_eq!(pl.author.as_deref(), Some("YouTube Music"));
        }
        other => panic!("expected YtHomeItem::Playlist, got {other:?}"),
    }

    assert_eq!(shelves[3].title, "Recommended artists");
    assert_eq!(shelves[3].items.len(), 1);
    match &shelves[3].items[0] {
        YtHomeItem::Artist(art) => {
            assert_eq!(art.browse_id, "UC_ARTIST_99");
            assert_eq!(art.name, "Kavinsky");
            assert_eq!(art.subscribers.as_deref(), Some("1.4M subscribers"));
        }
        other => panic!("expected YtHomeItem::Artist, got {other:?}"),
    }

    // 2. Lyrics: track with MPLYt_12345 tab vs track without lyrics tab
    let lyrics = client.get_lyrics("vid123").await.expect("get_lyrics vid123");
    assert_eq!(
        lyrics,
        Some(YtLyrics {
            text: "Verse 1 line 1\nVerse 1 line 2\n\nChorus line".to_string(),
            source: Some("Source: LyricFind".to_string()),
            timed_lines: Vec::new(),
        })
    );

    let no_lyrics = client
        .get_lyrics("vid_no_lyrics")
        .await
        .expect("get_lyrics without lyrics tab");
    assert_eq!(no_lyrics, None);

    // 3. set_like_status: unauthenticated rejected with Unauthorized (zero HTTP calls)
    for status in [
        YtLikeStatus::Like,
        YtLikeStatus::Indifferent,
        YtLikeStatus::Dislike,
    ] {
        let err = client
            .set_like_status("vid123", status)
            .await
            .expect_err("unauthenticated set_like_status must fail");
        assert!(
            matches!(err, YtMusicError::Unauthorized(_)),
            "expected YtMusicError::Unauthorized for {status:?}, got {err:?}"
        );
    }
    assert!(
        !recorded
            .lock()
            .iter()
            .any(|r| r.uri.starts_with("/youtubei/v1/like/")),
        "unauthenticated like requests must never hit network"
    );

    // Authenticated set_like_status hits like/like, like/removelike, like/dislike with SAPISIDHASH
    client.set_auth(Some(YtCookieAuth::from_cookie_str(
        "SID=abc; SAPISID=like_secret_sapisid",
    )));
    client
        .set_like_status("vid123", YtLikeStatus::Like)
        .await
        .expect("like/like");
    client
        .set_like_status("vid123", YtLikeStatus::Indifferent)
        .await
        .expect("like/removelike");
    client
        .set_like_status("vid123", YtLikeStatus::Dislike)
        .await
        .expect("like/dislike");

    // 4. Authenticated library albums & library artists
    let lib_albums = client
        .get_library_albums()
        .await
        .expect("get_library_albums");
    assert_eq!(lib_albums.len(), 2);
    assert_eq!(lib_albums[0].browse_id, "MPREb_LIB_1");
    assert_eq!(lib_albums[0].title, "Discovery");
    assert_eq!(lib_albums[0].year, Some(2001));
    assert_eq!(lib_albums[0].artists.len(), 1);
    assert_eq!(lib_albums[0].artists[0].name, "Daft Punk");
    assert_eq!(lib_albums[1].browse_id, "MPREb_LIB_2");
    assert_eq!(lib_albums[1].title, "Random Access Memories");
    assert_eq!(lib_albums[1].year, Some(2013));

    let lib_artists = client
        .get_library_artists()
        .await
        .expect("get_library_artists");
    assert_eq!(lib_artists.len(), 2);
    assert_eq!(lib_artists[0].browse_id, "UC_LIB_ART_1");
    assert_eq!(lib_artists[0].name, "Daft Punk");
    assert_eq!(lib_artists[0].subscribers.as_deref(), Some("18 songs"));
    assert_eq!(lib_artists[1].browse_id, "UC_LIB_ART_2");
    assert_eq!(lib_artists[1].name, "Justice");
    assert_eq!(
        lib_artists[1].subscribers.as_deref(),
        Some("900K subscribers")
    );

    // Verify all 3 like endpoints sent POST + SAPISIDHASH + target videoId
    let reqs = recorded.lock();
    for endpoint in [
        "/youtubei/v1/like/like",
        "/youtubei/v1/like/removelike",
        "/youtubei/v1/like/dislike",
    ] {
        let matched = reqs.iter().find(|r| r.method == "POST" && r.uri.starts_with(endpoint));
        let req = matched.expect("expected recorded POST to like endpoint");
        let body_val: Value =
            serde_json::from_str(&req.body).expect("like request body should be valid json");
        assert_eq!(
            body_val.pointer("/target/videoId").and_then(Value::as_str),
            Some("vid123"),
            "missing target.videoId for {endpoint}"
        );
        assert!(
            req.headers
                .iter()
                .any(|(k, v)| k == "authorization" && v.starts_with("SAPISIDHASH ")),
            "missing SAPISIDHASH authorization header for {endpoint}"
        );
        assert!(
            req.headers
                .iter()
                .any(|(k, v)| k == "cookie" && v.contains("SAPISID=like_secret_sapisid")),
            "missing SAPISID cookie for {endpoint}"
        );
    }

    handle.abort();
}

#[tokio::test]
async fn innertube_web_remix_two_column_cyrillic_dedup_suggestions_and_actions() {
    let recorded: Arc<Mutex<Vec<RecordedReq>>> = Arc::new(Mutex::new(Vec::new()));
    let recorded_srv = Arc::clone(&recorded);

    let (addr, handle) = spawn_test_server(move |req| {
        let recorded_srv = Arc::clone(&recorded_srv);
        async move {
            let (method, uri, headers, body) = read_req(req).await;
            let hdrs: Vec<(String, String)> = headers
                .iter()
                .filter_map(|(k, v)| {
                    v.to_str()
                        .ok()
                        .map(|vs| (k.as_str().to_string(), vs.to_string()))
                })
                .collect();
            recorded_srv.lock().push(RecordedReq {
                method: method.to_string(),
                uri: uri.clone(),
                headers: hdrs,
                body: body.clone(),
            });

            if uri == "/" {
                return Response::new(full_body(
                    r#"<html><script>ytcfg.set({"VISITOR_DATA":"CgtMOCK2COLVIS"});</script></html>"#,
                ));
            }

            let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            let resp_json = if uri.starts_with("/youtubei/v1/browse") {
                if let Some(cont) = parsed.get("continuation").and_then(Value::as_str) {
                    match cont {
                        "PL_REAL_CONT_2" => json!({
                            "onResponseReceivedActions": [{
                                "appendContinuationItemsAction": {
                                    "continuationItems": [{
                                        "musicResponsiveListItemRenderer": {
                                            "playlistItemData": { "videoId": "LM_VID_2" },
                                            "flexColumns": [
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Second Liked Song" }] } } },
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                                                    { "text": "Песня" }, { "text": " • " },
                                                    { "text": "Кино", "navigationEndpoint": { "browseEndpoint": { "browseId": "UC_KINO" } } },
                                                    { "text": " • " },
                                                    { "text": "3:40" }
                                                ] } } }
                                            ]
                                        }
                                    }]
                                }
                            }],
                            // Unrelated suggested shelf must NOT leak into playlist continuation
                            "contents": {
                                "musicShelfRenderer": {
                                    "title": { "runs": [{ "text": "Suggestions" }] },
                                    "contents": [{
                                        "musicResponsiveListItemRenderer": {
                                            "playlistItemData": { "videoId": "SUGGESTED_LEAK_CONT" },
                                            "flexColumns": [
                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Leaked Suggestion" }] } } }
                                            ]
                                        }
                                    }]
                                }
                            }
                        }),
                        "LIB_ALBUMS_CONT_2" => json!({
                            "continuationContents": {
                                "gridContinuation": {
                                    "items": [{
                                        "musicTwoRowItemRenderer": {
                                            "title": { "runs": [{ "text": "Page 2 Album" }] },
                                            "subtitle": { "runs": [{ "text": "Альбом" }, { "text": " • " }, { "text": "2024" }] },
                                            "navigationEndpoint": {
                                                "browseEndpoint": { "browseId": "MPREb_LIB_P2" }
                                            }
                                        }
                                    }]
                                }
                            }
                        }),
                        "LIB_PL_CONT_2" => json!({
                            "onResponseReceivedActions": [{
                                "appendContinuationItemsAction": {
                                    "continuationItems": [{
                                        "musicTwoRowItemRenderer": {
                                            "title": { "runs": [{ "text": "Page 2 Playlist" }] },
                                            "subtitle": { "runs": [{ "text": "Me" }] },
                                            "navigationEndpoint": {
                                                "browseEndpoint": { "browseId": "VLPL_P2" }
                                            }
                                        }
                                    }]
                                }
                            }]
                        }),
                        _ => json!({}),
                    }
                } else {
                    let bid = parsed.get("browseId").and_then(Value::as_str).unwrap_or("");
                    match bid {
                        // 1. twoColumnBrowseResultsRenderer album with straplineTextOne, Cyrillic "Альбом", secondSubtitle year, microformat cover fallback
                        "MPREb_2COL" => json!({
                            "microformat": {
                                "microformatDataRenderer": {
                                    "title": "Microformat Fallback Title",
                                    "thumbnail": {
                                        "thumbnails": [{ "url": "https://lh3.googleusercontent.com/micro-alb", "width": 544, "height": 544 }]
                                    }
                                }
                            },
                            "contents": {
                                "twoColumnBrowseResultsRenderer": {
                                    "tabs": [{
                                        "tabRenderer": {
                                            "content": {
                                                "sectionListRenderer": {
                                                    "contents": [{
                                                        "musicResponsiveHeaderRenderer": {
                                                            "title": { "runs": [{ "text": "Группа крови" }] },
                                                            "straplineTextOne": {
                                                                "runs": [{
                                                                    "text": "Кино",
                                                                    "navigationEndpoint": { "browseEndpoint": { "browseId": "UC_KINO" } }
                                                                }]
                                                            },
                                                            "subtitle": { "runs": [{ "text": "Альбом" }] },
                                                            "secondSubtitle": { "runs": [{ "text": "1988" }, { "text": " • " }, { "text": "11 треков" }] }
                                                        }
                                                    }]
                                                }
                                            }
                                        }
                                    }],
                                    "secondaryContents": {
                                        "sectionListRenderer": {
                                            "contents": [{
                                                "musicShelfRenderer": {
                                                    "contents": [{
                                                        "musicResponsiveListItemRenderer": {
                                                            "playlistItemData": { "videoId": "VID_KINO_1" },
                                                            "flexColumns": [
                                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Группа крови" }] } } },
                                                                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "4:45" }] } } }
                                                            ]
                                                        }
                                                    }]
                                                }
                                            }]
                                        }
                                    }
                                }
                            }
                        }),
                        // 2. twoColumnBrowseResultsRenderer LM playlist with straplineTextOne, Suggestions shelf & root continuation trap
                        "VLLM" => json!({
                            "microformat": {
                                "microformatDataRenderer": {
                                    "thumbnail": {
                                        "thumbnails": [{ "url": "https://lh3.googleusercontent.com/lm-cover", "width": 576, "height": 576 }]
                                    }
                                }
                            },
                            "contents": {
                                "twoColumnBrowseResultsRenderer": {
                                    "tabs": [{
                                        "tabRenderer": {
                                            "content": {
                                                "sectionListRenderer": {
                                                    "contents": [{
                                                        "musicEditablePlaylistDetailHeaderRenderer": {
                                                            "header": {
                                                                "musicResponsiveHeaderRenderer": {
                                                                    "title": { "runs": [{ "text": "Понравившиеся" }] },
                                                                    "straplineTextOne": { "runs": [{ "text": "NeXyS" }] },
                                                                    "subtitle": { "runs": [{ "text": "Автоплейлист" }] }
                                                                }
                                                            }
                                                        }
                                                    }]
                                                }
                                            }
                                        }
                                    }],
                                    "secondaryContents": {
                                        "sectionListRenderer": {
                                            "continuations": [{ "nextContinuationData": { "continuation": "SUGGESTIONS_ROOT_CONT_TRAP" } }],
                                            "contents": [
                                                {
                                                    "musicPlaylistShelfRenderer": {
                                                        "contents": [
                                                            {
                                                                "musicResponsiveListItemRenderer": {
                                                                    "playlistItemData": { "videoId": "LM_VID_1" },
                                                                    "flexColumns": [
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Звезда по имени Солнце" }] } } },
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                                                                            { "text": "Песня" }, { "text": " • " },
                                                                            { "text": "Кино" }, { "text": " • " },
                                                                            { "text": "3:45" }
                                                                        ] } } }
                                                                    ]
                                                                }
                                                            },
                                                            {
                                                                "continuationItemRenderer": {
                                                                    "continuationEndpoint": {
                                                                        "continuationCommand": { "token": "PL_REAL_CONT_2" }
                                                                    }
                                                                }
                                                            }
                                                        ]
                                                    }
                                                },
                                                {
                                                    "musicShelfRenderer": {
                                                        "title": { "runs": [{ "text": "Рекомендации" }] },
                                                        "contents": [{
                                                            "musicResponsiveListItemRenderer": {
                                                                "playlistItemData": { "videoId": "SUGGESTED_LEAK_1" },
                                                                "flexColumns": [
                                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Should Not Appear" }] } } }
                                                                ]
                                                            }
                                                        }]
                                                    }
                                                }
                                            ]
                                        }
                                    }
                                }
                            }
                        }),
                        // 3. Playlist with NO shelf continuation, ONLY root Suggestions continuation -> must NOT follow trap
                        "VLPL_NO_CONT" => json!({
                            "header": {
                                "musicResponsiveHeaderRenderer": {
                                    "title": { "runs": [{ "text": "Compact Playlist" }] },
                                    "straplineTextOne": { "runs": [{ "text": "Curator" }] }
                                }
                            },
                            "contents": {
                                "twoColumnBrowseResultsRenderer": {
                                    "secondaryContents": {
                                        "sectionListRenderer": {
                                            "continuations": [{ "nextContinuationData": { "continuation": "SUGGESTIONS_TRAP_NEVER_CALL" } }],
                                            "contents": [
                                                {
                                                    "musicPlaylistShelfRenderer": {
                                                        "contents": [{
                                                            "musicResponsiveListItemRenderer": {
                                                                "playlistItemData": { "videoId": "COMPACT_VID_1" },
                                                                "flexColumns": [
                                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Only Track" }] } } },
                                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Artist" }] } } }
                                                                ]
                                                            }
                                                        }]
                                                    }
                                                }
                                            ]
                                        }
                                    }
                                }
                            }
                        }),
                        // 4. Home + Explore parallel merge, watchPlaylistEndpoint Supermix, gridRenderer, multiRow
                        "FEmusic_home" => json!({
                            "contents": {
                                "singleColumnBrowseResultsRenderer": {
                                    "tabs": [{
                                        "tabRenderer": {
                                            "content": {
                                                "sectionListRenderer": {
                                                    "contents": [
                                                        {
                                                            "musicCarouselShelfRenderer": {
                                                                "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": { "runs": [{ "text": "Mixed for you" }] } } },
                                                                "contents": [
                                                                    {
                                                                        "musicTwoRowItemRenderer": {
                                                                            "title": { "runs": [{ "text": "My Supermix" }] },
                                                                            "subtitle": { "runs": [{ "text": "Кино, ДДТ и другие" }] },
                                                                            "navigationEndpoint": {
                                                                                "watchPlaylistEndpoint": { "playlistId": "RDTMAK5uy_SUPERMIX_1" }
                                                                            }
                                                                        }
                                                                    },
                                                                    {
                                                                        "musicTwoRowItemRenderer": {
                                                                            "title": { "runs": [{ "text": "Replay Mix" }] },
                                                                            "subtitle": { "runs": [{ "text": "YouTube Music" }] },
                                                                            "navigationEndpoint": {
                                                                                "browseEndpoint": { "browseId": "OLAK5uy_REPLAY_1" }
                                                                            }
                                                                        }
                                                                    }
                                                                ]
                                                            }
                                                        },
                                                        {
                                                            "musicCarouselShelfRenderer": {
                                                                "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": { "runs": [{ "text": "Quick picks" }] } } },
                                                                "contents": [{
                                                                    "musicTwoRowItemRenderer": {
                                                                        "title": { "runs": [{ "text": "Кукушка" }] },
                                                                        "subtitle": { "simpleText": "Песня • Кино" },
                                                                        "navigationEndpoint": { "watchEndpoint": { "videoId": "HOME_CYR_1" } }
                                                                    }
                                                                }]
                                                            }
                                                        }
                                                    ]
                                                }
                                            }
                                        }
                                    }]
                                }
                            }
                        }),
                        "FEmusic_explore" => json!({
                            "contents": {
                                "singleColumnBrowseResultsRenderer": {
                                    "tabs": [{
                                        "tabRenderer": {
                                            "content": {
                                                "sectionListRenderer": {
                                                    "contents": [
                                                        // Duplicate title (different case) -> must be deduplicated against Home!
                                                        {
                                                            "musicCarouselShelfRenderer": {
                                                                "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": { "runs": [{ "text": "QUICK PICKS" }] } } },
                                                                "contents": [{
                                                                    "musicTwoRowItemRenderer": {
                                                                        "title": { "runs": [{ "text": "Duplicate Shelf Item" }] },
                                                                        "navigationEndpoint": { "watchEndpoint": { "videoId": "DUP_VID" } }
                                                                    }
                                                                }]
                                                            }
                                                        },
                                                        // Unique Explore gridRenderer + musicMultiRowListItemRenderer
                                                        {
                                                            "gridRenderer": {
                                                                "header": { "gridHeaderRenderer": { "title": { "runs": [{ "text": "Новые альбомы" }] } } },
                                                                "items": [{
                                                                    "musicTwoRowItemRenderer": {
                                                                        "title": { "runs": [{ "text": "Explore Album" }] },
                                                                        "subtitle": { "runs": [{ "text": "Альбом" }, { "text": " • " }, { "text": "2026" }] },
                                                                        "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_EXP_1" } }
                                                                    }
                                                                }]
                                                            }
                                                        },
                                                        {
                                                            "musicShelfRenderer": {
                                                                "title": { "runs": [{ "text": "Trending Episodes" }] },
                                                                "contents": [{
                                                                    "musicMultiRowListItemRenderer": {
                                                                        "title": { "runs": [{ "text": "MultiRow Track" }] },
                                                                        "subtitle": { "runs": [{ "text": "Подкаст" }, { "text": " • " }, { "text": "Host Name" }, { "text": " • " }, { "text": "5:10" }] },
                                                                        "onTap": { "watchEndpoint": { "videoId": "MULTI_VID_1" } }
                                                                    }
                                                                }]
                                                            }
                                                        }
                                                    ]
                                                }
                                            }
                                        }
                                    }]
                                }
                            }
                        }),
                        // 5. Library artists (subscribed + track_artists with MPLAUC normalization & non-artist filtering)
                        "FEmusic_library_corpus_artists" => json!({
                            "contents": {
                                "musicShelfRenderer": {
                                    "contents": [
                                        {
                                            "musicResponsiveListItemRenderer": {
                                                "navigationEndpoint": { "browseEndpoint": { "browseId": "UC_SUB_1" } },
                                                "flexColumns": [
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Subscribed Artist" }] } } }
                                                ]
                                            }
                                        },
                                        // Non-artist item (playlist) -> MUST be rejected!
                                        {
                                            "musicResponsiveListItemRenderer": {
                                                "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPL_NOT_ARTIST" } },
                                                "flexColumns": [
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Bogus Playlist" }] } } }
                                                ]
                                            }
                                        }
                                    ]
                                }
                            }
                        }),
                        "FEmusic_library_corpus_track_artists" => json!({
                            "contents": {
                                "musicShelfRenderer": {
                                    "contents": [
                                        // Duplicate of UC_SUB_1 with MPLA prefix -> normalized & deduplicated!
                                        {
                                            "musicResponsiveListItemRenderer": {
                                                "navigationEndpoint": { "browseEndpoint": { "browseId": "MPLAUC_SUB_1" } },
                                                "flexColumns": [
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Subscribed Artist" }] } } }
                                                ]
                                            }
                                        },
                                        {
                                            "musicResponsiveListItemRenderer": {
                                                "navigationEndpoint": { "browseEndpoint": { "browseId": "MPLAUC_TRACK_2" } },
                                                "flexColumns": [
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Track Artist Two" }] } } }
                                                ]
                                            }
                                        }
                                    ]
                                }
                            }
                        }),
                        // 6. Library albums with non-album guard + pagination
                        "FEmusic_liked_albums" => json!({
                            "contents": {
                                "gridRenderer": {
                                    "continuations": [{ "nextContinuationData": { "continuation": "LIB_ALBUMS_CONT_2" } }],
                                    "items": [
                                        {
                                            "musicTwoRowItemRenderer": {
                                                "title": { "runs": [{ "text": "Valid Album" }] },
                                                "subtitle": { "runs": [{ "text": "Альбом" }, { "text": " • " }, { "text": "2023" }] },
                                                "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_LIB_P1" } }
                                            }
                                        },
                                        // Non-album responsive item -> MUST be rejected!
                                        {
                                            "musicResponsiveListItemRenderer": {
                                                "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPL_STRAY" } },
                                                "flexColumns": [
                                                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Stray Playlist" }] } } }
                                                ]
                                            }
                                        }
                                    ]
                                }
                            }
                        }),
                        "FEmusic_liked_playlists" => json!({
                            "contents": {
                                "gridRenderer": {
                                    "items": [
                                        {
                                            "musicTwoRowItemRenderer": {
                                                "title": { "runs": [{ "text": "Page 1 Playlist" }] },
                                                "navigationEndpoint": { "browseEndpoint": { "browseId": "VLPL_P1" } }
                                            }
                                        },
                                        {
                                            "continuationItemRenderer": {
                                                "continuationEndpoint": { "continuationCommand": { "token": "LIB_PL_CONT_2" } }
                                            }
                                        }
                                    ]
                                }
                            }
                        }),
                        // 7. Artist detail with similar_artists + album type guard (rejects VL/RDCLAK/UC from albums!)
                        "UC_KINO" => json!({
                            "header": {
                                "musicImmersiveHeaderRenderer": {
                                    "title": { "runs": [{ "text": "Кино" }] }
                                }
                            },
                            "contents": {
                                "singleColumnBrowseResultsRenderer": {
                                    "tabs": [{
                                        "tabRenderer": {
                                            "content": {
                                                "sectionListRenderer": {
                                                    "contents": [
                                                        {
                                                            "musicCarouselShelfRenderer": {
                                                                "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": { "runs": [{ "text": "Альбомы" }] } } },
                                                                "contents": [
                                                                    {
                                                                        "musicTwoRowItemRenderer": {
                                                                            "title": { "runs": [{ "text": "Группа крови" }] },
                                                                            "subtitle": { "runs": [{ "text": "Альбом" }, { "text": " • " }, { "text": "1988" }] },
                                                                            "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_GK" } }
                                                                        }
                                                                    },
                                                                    // Stray playlist inside carousel must NOT become an album!
                                                                    {
                                                                        "musicTwoRowItemRenderer": {
                                                                            "title": { "runs": [{ "text": "Best of Kino" }] },
                                                                            "navigationEndpoint": { "browseEndpoint": { "browseId": "RDCLAK5uy_KINO" } }
                                                                        }
                                                                    }
                                                                ]
                                                            }
                                                        },
                                                        {
                                                            "musicCarouselShelfRenderer": {
                                                                "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": { "runs": [{ "text": "Синглы" }] } } },
                                                                "contents": [{
                                                                    "musicTwoRowItemRenderer": {
                                                                        "title": { "runs": [{ "text": "Последний герой" }] },
                                                                        "subtitle": { "runs": [{ "text": "Сингл" }, { "text": " • " }, { "text": "1989" }] },
                                                                        "navigationEndpoint": { "browseEndpoint": { "browseId": "MPREb_SINGLE_1" } }
                                                                    }
                                                                }]
                                                            }
                                                        },
                                                        {
                                                            "musicCarouselShelfRenderer": {
                                                                "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": { "runs": [{ "text": "Похожие исполнители" }] } } },
                                                                "contents": [
                                                                    {
                                                                        "musicTwoRowItemRenderer": {
                                                                            "title": { "runs": [{ "text": "Наутилус Помпилиус" }] },
                                                                            "subtitle": { "runs": [{ "text": "500K subscribers" }] },
                                                                            "navigationEndpoint": { "browseEndpoint": { "browseId": "UC_NAUTILUS" } }
                                                                        }
                                                                    },
                                                                    {
                                                                        "musicTwoRowItemRenderer": {
                                                                            "title": { "runs": [{ "text": "Наутилус Помпилиус" }] },
                                                                            "navigationEndpoint": { "browseEndpoint": { "browseId": "UC_NAUTILUS" } }
                                                                        }
                                                                    },
                                                                    {
                                                                        "musicTwoRowItemRenderer": {
                                                                            "title": { "runs": [{ "text": "ДДТ" }] },
                                                                            "navigationEndpoint": { "browseEndpoint": { "browseId": "UC_DDT" } }
                                                                        }
                                                                    }
                                                                ]
                                                            }
                                                        }
                                                    ]
                                                }
                                            }
                                        }
                                    }]
                                }
                            }
                        }),
                        // 9. Timed lyrics browse
                        "MPLYt_TIMED_1" => json!({
                            "contents": {
                                "musicTimedLyricsRenderer": {
                                    "lyricsData": {
                                        "timedLyricsData": [
                                            {
                                                "lyricLine": "Тёплое место, но улицы ждут",
                                                "cueRange": { "startTimeMilliseconds": "12400", "endTimeMilliseconds": "16200" }
                                            },
                                            {
                                                "lyricLine": "Отпечатков наших ног",
                                                "cueRange": { "startTimeMilliseconds": 16200, "endTimeMilliseconds": 20100 }
                                            }
                                        ],
                                        "sourceMessage": "Source: Musixmatch"
                                    }
                                }
                            }
                        }),
                        _ => json!({}),
                    }
                }
            } else if uri.starts_with("/youtubei/v1/next") {
                if let Some(cont) = parsed.get("continuation").and_then(Value::as_str) {
                    assert_eq!(cont, "RADIO_CONT_2");
                    json!({
                        "continuationContents": {
                            "playlistPanelContinuation": {
                                "contents": [{
                                    "playlistPanelVideoRenderer": {
                                        "videoId": "RADIO_P2_VID",
                                        "title": { "runs": [{ "text": "Next Page Radio Track" }] },
                                        "longBylineText": { "runs": [{ "text": "Кино" }] },
                                        "lengthText": { "runs": [{ "text": "3:15" }] }
                                    }
                                }]
                            }
                        }
                    })
                } else {
                    let vid = parsed.get("videoId").and_then(Value::as_str).unwrap_or("");
                    let pid = parsed.get("playlistId").and_then(Value::as_str).unwrap_or("");
                    if vid == "VID_TIMED" {
                        json!({
                            "contents": {
                                "singleColumnMusicWatchNextResultsRenderer": {
                                    "tabbedRenderer": {
                                        "watchNextTabbedResultsRenderer": {
                                            "tabs": [{
                                                "tabRenderer": {
                                                    "title": "Текст",
                                                    "endpoint": { "browseEndpoint": { "browseId": "MPLYt_TIMED_1" } }
                                                }
                                            }]
                                        }
                                    }
                                }
                            }
                        })
                    } else if pid == "RDTMAK5uy_SUPERMIX_1" {
                        json!({
                            "contents": {
                                "singleColumnMusicWatchNextResultsRenderer": {
                                    "tabbedRenderer": {
                                        "watchNextTabbedResultsRenderer": {
                                            "tabs": [{
                                                "tabRenderer": {
                                                    "content": {
                                                        "musicQueueRenderer": {
                                                            "content": {
                                                                "playlistPanelRenderer": {
                                                                    "title": "Мой супермикс",
                                                                    "continuations": [{ "nextRadioContinuationData": { "continuation": "SUPERMIX_CONT_2" } }],
                                                                    "contents": [{
                                                                        "playlistPanelVideoWrapperRenderer": {
                                                                            "primaryRenderer": {
                                                                                "playlistPanelVideoRenderer": {
                                                                                    "videoId": "MIX_SONG_1",
                                                                                    "title": { "runs": [{ "text": "Спокойная ночь" }] },
                                                                                    "longBylineText": { "runs": [{ "text": "Кино" }] },
                                                                                    "lengthText": { "runs": [{ "text": "6:07" }] }
                                                                                }
                                                                            },
                                                                            "counterpart": [{
                                                                                "counterpartRenderer": {
                                                                                    "playlistPanelVideoRenderer": {
                                                                                        "videoId": "MIX_VIDEO_COUNTERPART_1",
                                                                                        "title": { "runs": [{ "text": "Спокойная ночь (Video)" }] }
                                                                                    }
                                                                                }
                                                                            }]
                                                                        }
                                                                    }]
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }]
                                        }
                                    }
                                }
                            }
                        })
                    } else {
                        // Verify VL prefix was stripped!
                        assert_eq!(pid, "PL_STRIPPED");
                        json!({
                            "contents": {
                                "playlistPanelRenderer": {
                                    "continuations": [{ "nextRadioContinuationData": { "continuation": "RADIO_CONT_2" } }],
                                    "contents": [{
                                        "playlistPanelVideoWrapperRenderer": {
                                            "primaryRenderer": {
                                                "playlistPanelVideoRenderer": {
                                                    "videoId": "PRIMARY_SONG_1",
                                                    "title": { "runs": [{ "text": "Primary Audio Track" }] },
                                                    "longBylineText": { "runs": [{ "text": "Artist Primary" }] },
                                                    "lengthText": { "runs": [{ "text": "3:30" }] }
                                                }
                                            },
                                            "counterpart": [{
                                                "counterpartRenderer": {
                                                    "playlistPanelVideoRenderer": {
                                                        "videoId": "COUNTERPART_VIDEO_DUP",
                                                        "title": { "runs": [{ "text": "Counterpart Video" }] }
                                                    }
                                                }
                                            }]
                                        }
                                    }]
                                }
                            }
                        })
                    }
                }
            } else if uri.starts_with("/youtubei/v1/search") {
                if let Some(cont) = parsed.get("continuation").and_then(Value::as_str) {
                    assert_eq!(cont, "SEARCH_CONT_PAGE_2");
                    json!({
                        "continuationContents": {
                            "musicShelfContinuation": {
                                "contents": [{
                                    "musicResponsiveListItemRenderer": {
                                        "playlistItemData": { "videoId": "SEARCH_P2_VID" },
                                        "flexColumns": [
                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Page 2 Song" }] } } },
                                            { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Песня" }, { "text": " • " }, { "text": "Кино" }] } } }
                                        ]
                                    }
                                }]
                            }
                        }
                    })
                } else {
                    json!({
                        "contents": {
                            "tabbedSearchResultsRenderer": {
                                "tabs": [{
                                    "tabRenderer": {
                                        "content": {
                                            "sectionListRenderer": {
                                                "contents": [
                                                    {
                                                        "musicCardShelfRenderer": {
                                                            "title": {
                                                                "runs": [{
                                                                    "text": "Кино",
                                                                    "navigationEndpoint": {
                                                                        "browseEndpoint": {
                                                                            "browseId": "UC_KINO",
                                                                            "browseEndpointContextSupportedConfigs": {
                                                                                "browseEndpointContextMusicConfig": { "pageType": "MUSIC_PAGE_TYPE_ARTIST" }
                                                                            }
                                                                        }
                                                                    }
                                                                }]
                                                            },
                                                            "subtitle": { "runs": [{ "text": "Исполнитель • 2M подписчиков" }] },
                                                            "contents": [{
                                                                "musicResponsiveListItemRenderer": {
                                                                    "playlistItemData": { "videoId": "TOP_NESTED_VID" },
                                                                    "flexColumns": [
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Пачка сигарет" }] } } },
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Песня" }, { "text": " • " }, { "text": "Кино" }, { "text": " • " }, { "text": "4:28" }] } } }
                                                                    ]
                                                                }
                                                            }]
                                                        }
                                                    },
                                                    {
                                                        "musicShelfRenderer": {
                                                            "title": { "runs": [{ "text": "Треки" }] },
                                                            "continuations": [{ "nextContinuationData": { "continuation": "SEARCH_CONT_PAGE_2" } }],
                                                            "contents": [{
                                                                "musicResponsiveListItemRenderer": {
                                                                    "playlistItemData": { "videoId": "SHELF_VID_1" },
                                                                    "flexColumns": [
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Перемен" }] } } },
                                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Трек" }, { "text": " • " }, { "text": "Кино" }] } } }
                                                                    ]
                                                                }
                                                            }]
                                                        }
                                                    }
                                                ]
                                            }
                                        }
                                    }
                                }]
                            }
                        }
                    })
                }
            } else if uri.starts_with("/youtubei/v1/subscription/")
                || uri.starts_with("/youtubei/v1/like/")
            {
                json!({ "status": "STATUS_SUCCEEDED" })
            } else {
                json!({})
            };

            let mut resp = Response::new(full_body(resp_json.to_string()));
            resp.headers_mut().insert(
                http::header::CONTENT_TYPE,
                http::HeaderValue::from_static("application/json"),
            );
            resp
        }
    })
    .await;

    let base_url = format!("http://{addr}");
    let router = Arc::new(
        YtGatewayRouter::new(YtTransportConfig::default()).expect("create yt gateway router"),
    );
    let client = YtMusicClient::with_endpoints(router, YtEndpointConfig::with_mock_base(&base_url));

    // 1. twoColumnBrowseResultsRenderer album: straplineTextOne artist, Cyrillic "Альбом", secondSubtitle year, microformat cover
    let album = client.get_album("MPREb_2COL").await.expect("get_album 2col");
    assert_eq!(album.title, "Группа крови");
    assert_eq!(album.artists.len(), 1);
    assert_eq!(album.artists[0].name, "Кино");
    assert_eq!(album.artists[0].browse_id.as_deref(), Some("UC_KINO"));
    assert_eq!(album.album_type.as_deref(), Some("album"));
    assert_eq!(album.year, Some(1988));
    assert_eq!(
        album.cover_url.as_deref(),
        Some("https://lh3.googleusercontent.com/micro-alb")
    );
    assert_eq!(album.tracks.len(), 1);
    assert_eq!(album.tracks[0].artists[0].name, "Кино");

    // 2. twoColumnBrowseResultsRenderer LM playlist: straplineTextOne author, Suggestions excluded, Cyrillic "Песня" stripped, appendContinuationItemsAction pagination
    let lm = client.get_playlist("LM").await.expect("get_playlist LM");
    assert_eq!(lm.title, "Понравившиеся");
    assert_eq!(lm.author.as_deref(), Some("NeXyS"));
    assert_eq!(
        lm.cover_url.as_deref(),
        Some("https://lh3.googleusercontent.com/lm-cover")
    );
    assert_eq!(lm.tracks.len(), 2);
    assert_eq!(lm.tracks[0].video_id, "LM_VID_1");
    assert_eq!(lm.tracks[0].artists.len(), 1);
    assert_eq!(lm.tracks[0].artists[0].name, "Кино");
    assert_eq!(lm.tracks[1].video_id, "LM_VID_2");
    assert_eq!(lm.tracks[1].artists[0].name, "Кино");
    assert!(!lm.tracks.iter().any(|t| t.video_id.starts_with("SUGGESTED_")));

    // Compact playlist must NOT follow root-level Suggestions continuation
    let compact = client
        .get_playlist("PL_NO_CONT")
        .await
        .expect("get_playlist compact");
    assert_eq!(compact.tracks.len(), 1);
    assert!(compact.continuation.is_none());

    // 3. playlistPanelVideoWrapperRenderer dedup + VL stripping + get_next_radio_page pagination
    let (radio_p1, radio_cont) = client
        .get_next_radio_page(None, Some("VLPL_STRIPPED"), None, None)
        .await
        .expect("get_next_radio_page p1");
    assert_eq!(radio_p1.len(), 1);
    assert_eq!(radio_p1[0].video_id, "PRIMARY_SONG_1");
    assert_eq!(radio_cont.as_deref(), Some("RADIO_CONT_2"));

    let (radio_p2, radio_cont2) = client
        .get_next_radio_page(None, None, None, radio_cont.as_deref())
        .await
        .expect("get_next_radio_page p2");
    assert_eq!(radio_p2.len(), 1);
    assert_eq!(radio_p2[0].video_id, "RADIO_P2_VID");
    assert!(radio_cont2.is_none());

    // 4. Radio-Mix playlist routed through /next + counterpart dedup
    let supermix = client
        .get_playlist("RDTMAK5uy_SUPERMIX_1")
        .await
        .expect("get_playlist supermix");
    assert_eq!(supermix.playlist_id, "RDTMAK5uy_SUPERMIX_1");
    assert_eq!(supermix.title, "Мой супермикс");
    assert_eq!(supermix.tracks.len(), 1);
    assert_eq!(supermix.tracks[0].video_id, "MIX_SONG_1");
    assert_eq!(supermix.continuation.as_deref(), Some("SUPERMIX_CONT_2"));

    // 5. Home + Explore parallel merge, dedup by lowercase title, watchPlaylistEndpoint Supermix, gridRenderer & multiRow
    let shelves = client.get_home_shelves().await.expect("get_home_shelves");
    assert_eq!(shelves.len(), 4);
    assert_eq!(shelves[0].title, "Mixed for you");
    assert_eq!(shelves[0].items.len(), 2);
    match &shelves[0].items[0] {
        YtHomeItem::Playlist(pl) => {
            assert_eq!(pl.playlist_id, "RDTMAK5uy_SUPERMIX_1");
            assert_eq!(pl.title, "My Supermix");
        }
        other => panic!("expected Supermix playlist, got {other:?}"),
    }
    match &shelves[0].items[1] {
        YtHomeItem::Playlist(pl) => {
            assert_eq!(pl.playlist_id, "OLAK5uy_REPLAY_1");
        }
        other => panic!("expected OLAK5uy_ playlist, got {other:?}"),
    }
    assert_eq!(shelves[1].title, "Quick picks");
    match &shelves[1].items[0] {
        YtHomeItem::Track(tr) => {
            assert_eq!(tr.video_id, "HOME_CYR_1");
            assert_eq!(tr.artists.len(), 1);
            assert_eq!(tr.artists[0].name, "Кино");
        }
        other => panic!("expected two-row track with Cyrillic stripped, got {other:?}"),
    }
    assert_eq!(shelves[2].title, "Новые альбомы");
    assert!(matches!(shelves[2].items[0], YtHomeItem::Album(_)));
    assert_eq!(shelves[3].title, "Trending Episodes");
    match &shelves[3].items[0] {
        YtHomeItem::Track(tr) => {
            assert_eq!(tr.video_id, "MULTI_VID_1");
            assert_eq!(tr.artists[0].name, "Host Name");
            assert_eq!(tr.duration_secs, Some(310));
        }
        other => panic!("expected multi-row track, got {other:?}"),
    }

    // 6. Library artists (both endpoints merged + MPLAUC normalized + non-artist filtered), albums & playlists paginated
    let lib_artists = client
        .get_library_artists()
        .await
        .expect("get_library_artists");
    assert_eq!(lib_artists.len(), 2);
    assert_eq!(lib_artists[0].browse_id, "UC_SUB_1");
    assert_eq!(lib_artists[1].browse_id, "UC_TRACK_2");

    let lib_albums = client
        .get_library_albums()
        .await
        .expect("get_library_albums");
    assert_eq!(lib_albums.len(), 2);
    assert_eq!(lib_albums[0].browse_id, "MPREb_LIB_P1");
    assert_eq!(lib_albums[1].browse_id, "MPREb_LIB_P2");

    let lib_pls = client
        .get_library_playlists()
        .await
        .expect("get_library_playlists");
    assert_eq!(lib_pls.len(), 2);
    assert_eq!(lib_pls[0].playlist_id, "PL_P1");
    assert_eq!(lib_pls[1].playlist_id, "PL_P2");

    // 7. Artist detail: similar_artists populated + deduped, album guard rejects RDCLAK playlist
    let artist = client.get_artist("UC_KINO").await.expect("get_artist");
    assert_eq!(artist.albums.len(), 1);
    assert_eq!(artist.albums[0].browse_id, "MPREb_GK");
    assert_eq!(artist.singles.len(), 1);
    assert_eq!(artist.singles[0].browse_id, "MPREb_SINGLE_1");
    assert_eq!(artist.similar_artists.len(), 2);
    assert_eq!(artist.similar_artists[0].browse_id, "UC_NAUTILUS");
    assert_eq!(artist.similar_artists[1].browse_id, "UC_DDT");

    // 8. Search musicCardShelfRenderer Top Result + nested contents + search_continuation
    let search_p1 = client
        .search("Кино", YtSearchFilter::All)
        .await
        .expect("search p1");
    assert_eq!(search_p1.artists.len(), 1);
    assert_eq!(search_p1.artists[0].browse_id, "UC_KINO");
    assert_eq!(search_p1.tracks.len(), 2);
    assert_eq!(search_p1.tracks[0].video_id, "TOP_NESTED_VID");
    assert_eq!(search_p1.tracks[0].artists[0].name, "Кино");
    assert_eq!(search_p1.tracks[1].video_id, "SHELF_VID_1");
    assert_eq!(search_p1.tracks[1].artists[0].name, "Кино");
    assert_eq!(search_p1.continuation.as_deref(), Some("SEARCH_CONT_PAGE_2"));

    let search_p2 = client
        .search_continuation("SEARCH_CONT_PAGE_2", YtSearchFilter::All)
        .await
        .expect("search p2");
    assert_eq!(search_p2.tracks.len(), 1);
    assert_eq!(search_p2.tracks[0].video_id, "SEARCH_P2_VID");
    assert_eq!(search_p2.tracks[0].artists[0].name, "Кино");

    // 9. Timed lyrics + set_artist_subscribed & set_playlist_liked (auth guard + payloads)
    let timed = client
        .get_lyrics("VID_TIMED")
        .await
        .expect("get_lyrics timed")
        .expect("timed lyrics present");
    assert_eq!(timed.source.as_deref(), Some("Source: Musixmatch"));
    assert_eq!(
        timed.timed_lines,
        vec![
            (12_400, "Тёплое место, но улицы ждут".to_string()),
            (16_200, "Отпечатков наших ног".to_string()),
        ]
    );
    assert!(timed.text.contains("Тёплое место"));

    // Unauthenticated subscribe / playlist-like rejected with Unauthorized
    assert!(matches!(
        client.set_artist_subscribed("UC_KINO", true).await,
        Err(YtMusicError::Unauthorized(_))
    ));
    assert!(matches!(
        client.set_playlist_liked("VLPL_P1", true).await,
        Err(YtMusicError::Unauthorized(_))
    ));

    // Authenticated subscribe / unsubscribe & playlist like / unlike
    client.set_auth(Some(YtCookieAuth::from_cookie_str(
        "SID=abc; SAPISID=sub_secret_sapisid",
    )));
    client
        .set_artist_subscribed("MPLAUC_KINO", true)
        .await
        .expect("subscribe");
    client
        .set_artist_subscribed("yt:UC_KINO", false)
        .await
        .expect("unsubscribe");
    client
        .set_playlist_liked("VLPL_P1", true)
        .await
        .expect("playlist like");
    client
        .set_playlist_liked("PL_P1", false)
        .await
        .expect("playlist unlike");

    let reqs = recorded.lock();
    assert!(
        !reqs
            .iter()
            .any(|r| r.body.contains("SUGGESTIONS_TRAP_NEVER_CALL")
                || r.body.contains("SUGGESTIONS_ROOT_CONT_TRAP")),
        "root Suggestions continuation must NEVER be requested"
    );

    let sub_req = reqs
        .iter()
        .find(|r| r.uri.starts_with("/youtubei/v1/subscription/subscribe"))
        .expect("subscription/subscribe recorded");
    let sub_body: Value = serde_json::from_str(&sub_req.body).expect("valid sub json");
    assert_eq!(sub_body.pointer("/channelIds/0").and_then(Value::as_str), Some("UC_KINO"));

    let unsub_req = reqs
        .iter()
        .find(|r| r.uri.starts_with("/youtubei/v1/subscription/unsubscribe"))
        .expect("subscription/unsubscribe recorded");
    let unsub_body: Value = serde_json::from_str(&unsub_req.body).expect("valid unsub json");
    assert_eq!(unsub_body.pointer("/channelIds/0").and_then(Value::as_str), Some("UC_KINO"));

    let pl_like_req = reqs
        .iter()
        .find(|r| r.uri.starts_with("/youtubei/v1/like/like"))
        .expect("playlist like/like recorded");
    let pl_like_body: Value = serde_json::from_str(&pl_like_req.body).expect("valid pl like json");
    assert_eq!(
        pl_like_body.pointer("/target/playlistId").and_then(Value::as_str),
        Some("PL_P1")
    );

    let pl_unlike_req = reqs
        .iter()
        .find(|r| r.uri.starts_with("/youtubei/v1/like/removelike"))
        .expect("playlist like/removelike recorded");
    let pl_unlike_body: Value =
        serde_json::from_str(&pl_unlike_req.body).expect("valid pl unlike json");
    assert_eq!(
        pl_unlike_body.pointer("/target/playlistId").and_then(Value::as_str),
        Some("PL_P1")
    );

    handle.abort();
}

#[tokio::test]
async fn get_home_shelves_survives_partial_failure_and_search_card_handles_track_and_album() {
    let (addr, handle) = spawn_test_server(move |req| async move {
        let (_method, uri, _headers, body) = read_req(req).await;
        if uri == "/" {
            return Response::new(full_body(
                r#"<html><script>ytcfg.set({"VISITOR_DATA":"CgtPARTIALHOME"});</script></html>"#,
            ));
        }
        let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        if uri.starts_with("/youtubei/v1/browse") {
            let bid = parsed.get("browseId").and_then(Value::as_str).unwrap_or("");
            if bid == "FEmusic_home" {
                let mut resp = Response::new(full_body("upstream home unavailable"));
                *resp.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
                return resp;
            }
            if bid == "FEmusic_explore" {
                let body_json = json!({
                    "contents": {
                        "musicCarouselShelfRenderer": {
                            "header": { "musicCarouselShelfBasicHeaderRenderer": { "title": { "runs": [{ "text": "Explore Fallback" }] } } },
                            "contents": [{
                                "musicTwoRowItemRenderer": {
                                    "title": { "runs": [{ "text": "Trending Song" }] },
                                    "subtitle": { "runs": [{ "text": "Песня" }, { "text": " • " }, { "text": "Fallback Artist" }] },
                                    "navigationEndpoint": { "watchEndpoint": { "videoId": "EXP_ONLY_VID" } }
                                }
                            }]
                        }
                    }
                });
                return Response::new(full_body(body_json.to_string()));
            }
        }
        if uri.starts_with("/youtubei/v1/search") {
            let query = parsed.get("query").and_then(Value::as_str).unwrap_or("");
            let resp_json = if query == "track-card" {
                json!({
                    "contents": {
                        "musicCardShelfRenderer": {
                            "title": {
                                "runs": [{
                                    "text": "Nightcall",
                                    "navigationEndpoint": {
                                        "watchEndpoint": {
                                            "videoId": "CARD_TRK_1",
                                            "watchEndpointMusicSupportedConfigs": {
                                                "watchEndpointMusicConfig": { "musicVideoType": "MUSIC_VIDEO_TYPE_ATV" }
                                            }
                                        }
                                    }
                                }]
                            },
                            "subtitle": {
                                "runs": [
                                    { "text": "Песня" },
                                    { "text": " • " },
                                    { "text": "Kavinsky", "navigationEndpoint": { "browseEndpoint": { "browseId": "UC_KAV" } } },
                                    { "text": " • " },
                                    { "text": "4:18" }
                                ]
                            },
                            "subtitleBadges": [{ "musicInlineBadgeRenderer": { "icon": { "iconType": "MUSIC_EXPLICIT_BADGE" } } }]
                        }
                    }
                })
            } else {
                json!({
                    "contents": {
                        "musicCardShelfRenderer": {
                            "title": {
                                "runs": [{
                                    "text": "OutRun",
                                    "navigationEndpoint": {
                                        "browseEndpoint": {
                                            "browseId": "MPREb_CARD_ALB",
                                            "browseEndpointContextSupportedConfigs": {
                                                "browseEndpointContextMusicConfig": { "pageType": "MUSIC_PAGE_TYPE_ALBUM" }
                                            }
                                        }
                                    }
                                }]
                            },
                            "subtitle": {
                                "runs": [
                                    { "text": "Альбом" },
                                    { "text": " • " },
                                    { "text": "Kavinsky", "navigationEndpoint": { "browseEndpoint": { "browseId": "UC_KAV" } } },
                                    { "text": " • " },
                                    { "text": "2013" }
                                ]
                            }
                        }
                    }
                })
            };
            return Response::new(full_body(resp_json.to_string()));
        }
        Response::new(full_body("{}"))
    })
    .await;

    let base_url = format!("http://{addr}");
    let router = Arc::new(
        YtGatewayRouter::new(YtTransportConfig::default()).expect("create yt gateway router"),
    );
    let client = YtMusicClient::with_endpoints(router, YtEndpointConfig::with_mock_base(&base_url));

    // Even when FEmusic_home returns 500, get_home_shelves returns FEmusic_explore cleanly
    let shelves = client.get_home_shelves().await.expect("partial home failure fallback");
    assert_eq!(shelves.len(), 1);
    assert_eq!(shelves[0].title, "Explore Fallback");
    match &shelves[0].items[0] {
        YtHomeItem::Track(tr) => {
            assert_eq!(tr.video_id, "EXP_ONLY_VID");
            assert_eq!(tr.artists.len(), 1);
            assert_eq!(tr.artists[0].name, "Fallback Artist");
        }
        other => panic!("expected Explore track, got {other:?}"),
    }

    // musicCardShelfRenderer Track Top Result
    let tr_res = client.search("track-card", YtSearchFilter::All).await.expect("track card");
    assert_eq!(tr_res.tracks.len(), 1);
    assert_eq!(tr_res.tracks[0].video_id, "CARD_TRK_1");
    assert_eq!(tr_res.tracks[0].artists[0].name, "Kavinsky");
    assert_eq!(tr_res.tracks[0].duration_secs, Some(258));
    assert!(tr_res.tracks[0].is_explicit);

    // musicCardShelfRenderer Album Top Result
    let alb_res = client.search("album-card", YtSearchFilter::All).await.expect("album card");
    assert_eq!(alb_res.albums.len(), 1);
    assert_eq!(alb_res.albums[0].browse_id, "MPREb_CARD_ALB");
    assert_eq!(alb_res.albums[0].album_type.as_deref(), Some("album"));
    assert_eq!(alb_res.albums[0].year, Some(2013));
    assert_eq!(alb_res.albums[0].artists[0].name, "Kavinsky");

    handle.abort();
}

#[tokio::test]
#[ignore = "live read-only probe against music.youtube.com"]
async fn live_innertube_full_youtube_only_smoke() {
    let router = Arc::new(
        YtGatewayRouter::new(YtTransportConfig::default()).expect("create yt gateway router"),
    );
    let client = YtMusicClient::new(router);

    // 1. Live Home + Explore merged shelves
    let shelves = client.get_home_shelves().await.expect("live get_home_shelves");
    assert!(!shelves.is_empty(), "expected non-empty live YT home shelves");
    let mut first_album_id = None;
    let mut first_playlist_id = None;
    let mut track_count = 0usize;
    for sh in &shelves {
        eprintln!("[LIVE HOME] shelf={:?} items={}", sh.title, sh.items.len());
        for it in &sh.items {
            match it {
                YtHomeItem::Track(t) => {
                    track_count += 1;
                    assert!(
                        !t.artists.iter().any(|a| a.name.eq_ignore_ascii_case("song") || a.name == "Песня"),
                        "bad artist token parsed on track {:?}",
                        t
                    );
                }
                YtHomeItem::Album(a) => {
                    if first_album_id.is_none() {
                        first_album_id = Some(a.browse_id.clone());
                    }
                }
                YtHomeItem::Playlist(p) => {
                    if first_playlist_id.is_none() {
                        first_playlist_id = Some(p.browse_id.clone());
                    }
                }
                YtHomeItem::Artist(_) => {}
            }
        }
    }
    assert!(track_count > 0, "expected trending/home tracks from merged Home+Explore");
    let alb_id = first_album_id.expect("expected at least one album from Home+Explore");
    let pl_id = first_playlist_id.expect("expected at least one playlist from Home+Explore");

    // 2. Live Album open (twoColumnBrowseResultsRenderer + straplineTextOne)
    let alb = client.get_album(&alb_id).await.expect("live get_album");
    eprintln!(
        "[LIVE ALBUM] title={:?} artists={:?} year={:?} cover={} tracks={}",
        alb.title,
        alb.artists.iter().map(|a| &a.name).collect::<Vec<_>>(),
        alb.year,
        alb.cover_url.is_some(),
        alb.tracks.len()
    );
    assert!(!alb.title.is_empty());
    assert!(!alb.tracks.is_empty(), "live album must have tracks");
    assert!(alb.cover_url.is_some(), "live album must have cover");

    // 3. Live Playlist open
    let pl = client.get_playlist(&pl_id).await.expect("live get_playlist");
    eprintln!(
        "[LIVE PLAYLIST] title={:?} author={:?} cover={} tracks={}",
        pl.title,
        pl.author,
        pl.cover_url.is_some(),
        pl.tracks.len()
    );
    assert!(!pl.title.is_empty());
    assert!(!pl.tracks.is_empty(), "live playlist must have tracks");
    assert!(pl.cover_url.is_some(), "live playlist must have cover");

    // 4. Live Search (All + Cyrillic artist check + Artist detail + similar_artists)
    let sr = client.search("Linkin Park", YtSearchFilter::All).await.expect("live search");
    eprintln!(
        "[LIVE SEARCH] tracks={} albums={} artists={} playlists={} cont={}",
        sr.tracks.len(),
        sr.albums.len(),
        sr.artists.len(),
        sr.playlists.len(),
        sr.continuation.is_some()
    );
    assert!(!sr.tracks.is_empty());
    assert!(!sr.albums.is_empty(), "expected albums from live itemSectionRenderer All search");
    assert!(!sr.playlists.is_empty(), "expected playlists from live itemSectionRenderer All search");
    for t in &sr.tracks {
        assert!(
            !t.artists.iter().any(|a| a.name == "Песня" || a.name == "Видео"),
            "Cyrillic token leaked as artist: {:?}",
            t
        );
    }
    let art_id = sr.artists.first().expect("expected Linkin Park in artists").browse_id.clone();
    let art = client.get_artist(&art_id).await.expect("live get_artist");
    eprintln!(
        "[LIVE ARTIST] name={:?} top_tracks={} albums={} singles={} similar={}",
        art.name,
        art.top_tracks.len(),
        art.albums.len(),
        art.singles.len(),
        art.similar_artists.len()
    );
    assert!(!art.top_tracks.is_empty());
    assert!(!art.albums.is_empty());
    assert!(
        art.albums.iter().all(|a| a.browse_id.starts_with("MPREb")),
        "non-album leaked into artist.albums: {:?}",
        art.albums.iter().map(|a| &a.browse_id).collect::<Vec<_>>()
    );
    assert!(!art.similar_artists.is_empty(), "expected similar_artists on live artist");

    // 5. Live Radio / Wave (no consecutive duplicate Song+Video!)
    let (radio_tracks, cont) = client
        .get_next_radio_page(Some("dQw4w9WgXcQ"), None, None, None)
        .await
        .expect("live get_next_radio_page");
    eprintln!("[LIVE RADIO] tracks={} cont={}", radio_tracks.len(), cont.is_some());
    assert!(radio_tracks.len() >= 10);
    for pair in radio_tracks.windows(2) {
        assert_ne!(
            pair[0].title.to_lowercase(),
            pair[1].title.to_lowercase(),
            "consecutive duplicate Song+Video in radio: {:?} vs {:?}",
            pair[0],
            pair[1]
        );
    }

    // 6. Live Lyrics
    let lyr = client
        .get_lyrics("dQw4w9WgXcQ")
        .await
        .expect("live get_lyrics")
        .expect("expected lyrics for dQw4w9WgXcQ");
    eprintln!(
        "[LIVE LYRICS] len={} source={:?} timed={}",
        lyr.text.len(),
        lyr.source,
        lyr.timed_lines.len()
    );
    assert!(lyr.text.contains("strangers to love"));

    // 7. Live Moods & Genres + Category drill-down (`FEmusic_moods_and_genres`)
    let mg_sections = client
        .get_moods_and_genres()
        .await
        .expect("live get_moods_and_genres");
    eprintln!(
        "[LIVE MOODS&GENRES] sections={} counts={:?}",
        mg_sections.len(),
        mg_sections
            .iter()
            .map(|s| (&s.title, s.items.len()))
            .collect::<Vec<_>>()
    );
    assert!(mg_sections.len() >= 2, "expected Moods and Genres sections");
    let first_cat = &mg_sections[0].items[0];
    let cat_shelves = client
        .get_mood_genre_category(&first_cat.browse_id, &first_cat.params)
        .await
        .expect("live get_mood_genre_category");
    eprintln!(
        "[LIVE CATEGORY] title={:?} shelves={} first_shelf_items={}",
        first_cat.title,
        cat_shelves.len(),
        cat_shelves.first().map_or(0, |s| s.items.len())
    );
    assert!(!cat_shelves.is_empty(), "category must return real shelves");
}

#[test]
fn parse_moods_and_genres_extracts_sections_params_and_hex_colors() {
    let payload = json!({
        "contents": {
            "singleColumnBrowseResultsRenderer": {
                "tabs": [{
                    "tabRenderer": {
                        "content": {
                            "sectionListRenderer": {
                                "contents": [
                                    {
                                        "gridRenderer": {
                                            "header": {
                                                "gridHeaderRenderer": {
                                                    "title": { "runs": [{ "text": "Настроения и события" }] }
                                                }
                                            },
                                            "items": [
                                                {
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": { "runs": [{ "text": "В дороге" }] },
                                                        "solid": { "leftStripeColor": 4294951424u64 },
                                                        "clickCommand": {
                                                            "browseEndpoint": {
                                                                "browseId": "FEmusic_moods_and_genres_category",
                                                                "params": "ggMPOg1uX044"
                                                            }
                                                        }
                                                    }
                                                }
                                            ]
                                        }
                                    },
                                    {
                                        "gridRenderer": {
                                            "header": {
                                                "gridHeaderRenderer": {
                                                    "title": { "runs": [{ "text": "Жанры" }] }
                                                }
                                            },
                                            "items": [
                                                {
                                                    "musicNavigationButtonRenderer": {
                                                        "buttonText": { "runs": [{ "text": "Рок" }] },
                                                        "solid": { "leftStripeColor": 4291611852u64 },
                                                        "clickCommand": {
                                                            "browseEndpoint": {
                                                                "browseId": "FEmusic_moods_and_genres_category",
                                                                "params": "ggMPOg1uX3JvY2s"
                                                            }
                                                        }
                                                    }
                                                }
                                            ]
                                        }
                                    }
                                ]
                            }
                        }
                    }
                }]
            }
        }
    });

    let sections = noctune_ytmusic::parse_moods_and_genres(&payload);
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0].title, "Настроения и события");
    assert_eq!(sections[0].items.len(), 1);
    assert_eq!(sections[0].items[0].title, "В дороге");
    assert_eq!(sections[0].items[0].browse_id, "FEmusic_moods_and_genres_category");
    assert_eq!(sections[0].items[0].params, "ggMPOg1uX044");
    assert_eq!(sections[0].items[0].color_hex.as_deref(), Some("#FFC200"));
    assert_eq!(sections[1].title, "Жанры");
    assert_eq!(sections[1].items[0].title, "Рок");
    assert_eq!(sections[1].items[0].color_hex.as_deref(), Some("#CCCCCC"));
}
