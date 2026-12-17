# RelayCast

Настольное Windows-приложение на **Rust** для быстрого P2P-доступа к рабочему столу и совместных игр (в духе Parsec) — **бесплатно, без аренды серверов и без VPN**.

## Возможности

- **Единый бинарник `RelayCast.exe` на Rust + WebView2**:
  - Весь интерфейс (`public/`) вшит прямо внутрь `.exe` через `rust-embed`.
  - Встроенный движок ввода на Win32 `SendInput` (`crates/relaycast-core/src/input.rs`) с поддержкой DPI-scaling, `VirtualDesk` (мультимониторность), физического `KeyboardEvent.code` маппинга и аккумулятора субпиксельного относительного движения мыши для 3D/игр.
- **Стартует сразу с правами администратора Windows (UAC `requireAdministrator`)**:
  - Манифест встроен в ресурсы `RelayCast.exe`, поэтому удалённое управление работает даже в Диспетчере задач, окнах системных настроек и играх без отдельного агента и PIN-кодов.
- **Два основных способа подключения без платных серверов**:
  1. **Короткий код комнаты (`XXXX-XXXX`)**: сигналинг проходит с сквозным шифрованием **AES-256-GCM** через публичные бесплатные WSS MQTT-релеи (HiveMQ / EMQX) только для обмена WebRTC SDP/ICE. Видео, звук, мышь и клавиатура передаются **напрямую P2P (WebRTC DataChannel)**.
  2. **Прямой IP (`IP:38420`) и компактный `IP-код` (`IP-XXXXX-XXXXX-XXXXX`)**: приложение автоматически добавляет правило Windows Firewall (`netsh advfirewall`), запрашивает проброс порта на роутере через **UPnP (`igd-next`)**, определяет локальный LAN IPv4 и внешний IPv4 (STUN RFC 5389) и принимает прямые подключения вообще без посредников.
- **Резервный офлайн-режим (`RC2...`)**: для сетей с полной блокировкой и релеев, и портов (скрыт в сворачиваемом блоке внизу).

## Структура проекта

- `crates/relaycast-core` — ядро на Rust:
  - `code.rs` — генерация и классификация кодов комнат / IP / `IP-код` (CRC-8) + AES-256-GCM & HMAC-SHA256
  - `input.rs` — нативный Win32 `SendInput` + `MapVirtualKeyW`
  - `mqtt.rs` — минималистичный MQTT 3.1.1 over WSS парсер/сериализатор
  - `net.rs` — LAN IPv4, STUN, UPnP/IGD порт-маппинг и Windows Firewall
  - `signaling.rs` — мультирелейный E2E MQTT сигналинг и Direct WS клиент
  - `server.rs` — встроенный Axum HTTP/WS сервер (`/local-ws`, Direct `/ws`, `rust-embed`)
- `crates/relaycast-app` — Windows GUI-оболочка (`tao` + `wry` WebView2 + DWM dark titlebar + UAC манифест + иконка).
- `public/` — современный интерфейс на HTML/CSS/ES-модулях с автоопределением цели подключения (`target-detect.js`), WebRTC P2P (`app.js`, `codec-sdp.js`) и захватом ввода (`input-capture.js`).
- `tests/frontend.test.mjs` — модульные тесты фронтенда на встроенном `node --test`.

## Сборка из исходников (Windows)

### MSVC (стандартный toolchain Rust для Windows)

```powershell
cargo test -p relaycast-core
cargo build --release --bin RelayCast
```

### GNU + LLVM-MinGW (`x86_64-pc-windows-gnu`)

Если используется GNU toolchain с `llvm-mingw` UCRT в `PATH`, передайте `link-self-contained=yes`:

```powershell
$env:RUSTFLAGS = "-C link-self-contained=yes"
cargo test -p relaycast-core
cargo build --release --bin RelayCast
```

Готовый файл появится в `target\release\RelayCast.exe`. При первом запуске Windows запросит подтверждение UAC.

## Горячие клавиши

- `Esc` или `Ctrl + Shift + M` (а также `Ctrl + Shift + L`) — освободить захваченный курсор
- `Alt + Shift + C` — скрыть / открыть боковую панель (режим кинотеатра)
