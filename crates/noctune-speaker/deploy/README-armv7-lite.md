# Noctune Speaker — ARMv7 Lite (`armv7-unknown-linux-gnueabihf`, glibc <= 2.28)

Сборка `--no-default-features --features lite` для 32-битных ARMv7 устройств с ограниченной ОЗУ/флэш и старой glibc — в частности, для **Яндекс Станции Лайт 1-го поколения** (`YNDX-00025`, `Amlogic A113X`, `armhf`, `glibc 2.30`, 238 МБ ОЗУ, ~15 МБ свободно в `/data`).

## Особенности сборки `lite`
- **Только ALSA** (`libasound.so.2`) — без `libpipewire`, `libdbus`, `libssl`/`libcrypto` и `libstdc++`.
- **TLS на `rustls` со встроенными Mozilla CA (`webpki-roots`)** — не требует `/etc/ssl/certs` на устройстве (нужно лишь синхронизированное время `chrony`/`ntp`).
- **Собрано под `glibc 2.28`** — работает на `glibc >= 2.28` (включая `glibc 2.30` на Станции Лайт 1).
- **Минимальное потребление ОЗУ и флэш**: вырезаны ML/стем-сплиттер (`ort`), C++ time-stretch (`signalsmith-stretch`) и `iroh` P2P; Tokio ограничен 2 рабочими потоками; дефолтный `cache_mb = 12`, `idle_release_secs = 10`.

## Быстрый старт на Яндекс Станции Лайт 1 (ADB / SSH)

```sh
# 1. Создать папку постоянных данных (конфиги + токен займут < 30 КБ)
mkdir -p /data/noctune /tmp/noctune-cache

# 2. Закинуть бинарник (в /data/noctune если хватает места, либо в /tmp при тесте)
chmod +x /data/noctune/noctune-speaker

# 3. Проверить ALSA-устройства
/data/noctune/noctune-speaker devices

# 4. Войти в Яндекс Музыку (QR прямо в терминале или OAuth-токен)
MALLOC_ARENA_MAX=2 /data/noctune/noctune-speaker --data-dir /data/noctune login --qr --ascii
# или:
MALLOC_ARENA_MAX=2 /data/noctune/noctune-speaker --data-dir /data/noctune login --token "<YA_OAUTH_TOKEN>"

# 5. Привязать к комнате Noctune Connect (8-значный код из приложения Noctune)
MALLOC_ARENA_MAX=2 /data/noctune/noctune-speaker --data-dir /data/noctune pair \
  --code "NC-XXXX-XXXX" --name "Станция Лайт"

# 6. Запустить (кэш в /tmp, чтобы не забивать /data; освобождение ALSA через 10с паузы)
MALLOC_ARENA_MAX=2 /data/noctune/noctune-speaker --data-dir /data/noctune run \
  --cache-dir /tmp/noctune-cache \
  --cache-mb 12 \
  --idle-release-secs 10 \
  --quality high
```

### Автозапуск (BusyBox `/etc/init.d`)
Готовый скрипт лежит в `deploy/S99noctune-speaker`. Для установки на read-only rootfs:
```sh
mount -o remount,rw /
cp deploy/S99noctune-speaker /etc/init.d/S99noctune-speaker
chmod +x /etc/init.d/S99noctune-speaker
mount -o remount,ro /
/etc/init.d/S99noctune-speaker start
```

> **Совет по ALSA и Алисе:** Используйте `--audio-device default` (по умолчанию) и `--idle-release-secs 10`, чтобы колонка быстро освобождала `AML-AUGESOUND` на паузе. При необходимости можно задать конкретное PCM-устройство из вывода `noctune-speaker devices`.
