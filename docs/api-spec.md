# Yandex Music API Spec (verified live against Desktop 5.128.0)

## Base & Headers
- Base URL: `https://api.music.yandex.net/`
- Auth: `Authorization: OAuth <token>`
- Client header:
  - Linux: `X-Yandex-Music-Client: YandexMusicDesktopAppLinux/5.128.0` (HMAC secret: `uVNvVMAvdrvjtwN0VlhEt2`)
  - Windows: `X-Yandex-Music-Client: YandexMusicDesktopAppWindows/5.128.0` (HMAC secret: `kzqU4XhfCaY6B6JTHODeq5`)
  - macOS: `X-Yandex-Music-Client: YandexMusicDesktopAppDarwin/5.128.0` (HMAC secret: `uz0zSpaYCLmgk6C7YLdo5F`)
- `X-Yandex-Music-Without-Invocation-Info: 1` (returns payload directly without `{invocationInfo, result}` envelope)
- `Accept-Language: ru`

## OAuth (Desktop)
- Authorize URL: `https://oauth.yandex.ru/authorize?response_type=token&client_id=97fe03033fa34407ac9bcf91d5afed5b&scope=music:content+music:read+music:write`
- Local auto-import sources (Linux):
  1. `~/.config/noctune/auth.json` (с авто-миграцией из `~/.config/ym-native/auth.json`)
  2. `/tmp/cider_ctl_ym_auth_<uid>.json`
  3. `~/.config/YandexMusic/Local Storage/leveldb/*.ldb` / `*.log` (regex `y0_[A-Za-z0-9_-]{30,}`)

## Audio Download (`GET get-file-info`)
- Query params: `ts`, `trackId`, `quality` (`lossless` | `nq` | `lq`), `codecs` (`flac,flac-mp4,aac,aac-mp4,he-aac,he-aac-mp4,mp3`), `transports` (`encraw`), `sign`
- String-to-sign: `"{ts}{trackId}{quality}{codecs_joined_no_commas}{transport}"`
- `sign`: standard Base64 of `HMAC-SHA256(secretKey, string_to_sign)` with last char (`=`) stripped.
- Response: `{ downloadInfo: { trackId, quality, codec, bitrate, transport, key, gain, urls, url, realId } }`
- `encraw` decryption: **AES-128-CTR** with 16-byte key (`hex::decode(key)`), 128-bit big-endian counter starting at `0` (`iv = [0u8; 16]`). For HTTP `Range` offset `N` (16-byte aligned), counter = `N / 16` in big-endian `u128`.
- Lossless tracks are typically delivered as `flac-mp4` (FLAC inside ISO BMFF/MP4 `ftypisom`) or raw `flac`.

## Synced Lyrics (`GET tracks/{trackId}/lyrics`)
- Query params: `sign`, `timeStamp`, `format` (`LRC` | `TEXT`)
- String-to-sign: `"{trackId}{timeStamp}"`
- `sign`: standard Base64 of `HMAC-SHA256(secretKey, string_to_sign)` (keep trailing `=`).
- Response: `{ downloadUrl, lyricId, externalLyricId, writers, major }` -> `GET downloadUrl` returns UTF-8 LRC text.

## Rotor v2 ("My Vibe")
- `POST rotor/session/new`: `{ seeds: ["user:onyourwave" | "track:<id>" | "artist:<id>" | "playlist:<uid>:<kind>" | ...], includeTracksInResponse: true, includeWaveModel: true, interactive: true }`
- `POST rotor/session/{radioSessionId}/tracks`: `{ queue: [trackIds...] }`
- `POST rotor/session/{radioSessionId}/feedback/`: `{ event: { type: "radioStarted"|"trackStarted"|"trackFinished"|"skip"|"like"|"dislike", trackId, totalPlayedSeconds, timestamp }, batchId, from }`
- `GET rotor/wave/settings?seeds=user:onyourwave`

## Library, Playlists, Catalog, Search, History
- `GET account/status`
- `GET users/{uid}/likes/tracks` (`library.tracks[]`, `library.revision`)
- `POST users/{uid}/likes/tracks/add?track-id=<id>` / `POST users/{uid}/likes/tracks/<id>/remove`
- `POST users/{uid}/dislikes/tracks/add?track-id=<id>` / `POST users/{uid}/dislikes/tracks/<id>/remove`
- `POST tracks` (form `track-ids=id1,id2,...`)
- `GET users/{uid}/playlists/list` & `GET users/{ownerUid}/playlists/{kind}`
- `POST users/{uid}/playlists/create?title=...&visibility=private|public`
- `POST users/{uid}/playlists/{kind}/name` (form `value=...`)
- `POST users/{uid}/playlists/{kind}/delete`
- `POST users/{uid}/playlists/{kind}/change-relative` (form `revision=...&diff=[...]`)
- `GET landing3?blocks=personalplaylists,promotions,new-releases,new-playlists,mixes,chart`
- `GET search?text=...&type=all|track|artist|album|playlist|podcast&page=0`
- `GET search/suggest?part=...`
- `GET artists/{artistId}/brief-info` & `GET artists/{artistId}/tracks?page=0&page-size=50`
- `GET albums/{albumId}/with-tracks`
- `GET users/{uid}/likes/albums` & `GET users/{uid}/likes/artists`
- `GET music-history`
- `POST play-audio` (playback scrobbling)

## Ynison Multi-Device Sync
- Redirector WS: `wss://ynison.music.yandex.ru/redirector.YnisonRedirectService/GetRedirectToYnison`
- State Hub WS: `wss://{host}/ynison_state.YnisonStateService/PutYnisonState`
- Subprotocol carries auth & `Ynison-Device-Info` JSON (`app_name`, `type`).
