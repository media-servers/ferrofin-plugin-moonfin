# Moonfin (Moonbase) Plugin for Ferrofin

A sandboxed Rust WASM (`wasm32-wasip2` / `ferrofin:plugin@0.5.0`) backend plugin for [Ferrofin](https://github.com/mangoleaf/ferrofin) providing full API compatibility for the **Moonfin Mobile App (`Moonfin-Core`)**, ported from [Moonfin-Client/Plugin](https://github.com/Moonfin-Client/Plugin) (Moonbase).

## Features

- **Discovery & Capability Flags (`/Moonfin/Ping`, `/Moonfin/Whoami`)**: Reports plugin availability, version, enabled features, and layered default settings.
- **Multi-Profile Settings Sync (`/Moonfin/Settings`, `/Moonfin/Settings/Profile/{profile}`, `/Moonfin/Settings/Resolved/{profile}`, `/Moonfin/Defaults`)**:
  - Supports `global`, `mobile`, `desktop`, and `tv` profiles.
  - Persists per-user profiles in Ferrofin plugin KV state (`user:{user_id}:settings:{profile}`).
  - Handles `/Moonfin/Settings/Stream` with `501 Not Implemented` (`{"supported": false, "transport": "none"}`) so Moonfin Mobile smoothly uses pull/push sync without hanging.
- **Per-User PIN Protection (`/Moonfin/Pin`, `/Moonfin/Pin/Verify`, `/Moonfin/Users/{userId}/Pin`)**:
  - Stores salted SHA-256 hashes (`salt:hex_hash`)—never plaintext PINs.
  - Enforces progressive lockout (`429 Too Many Requests` + `Retry-After`) after 5 failed guesses.
- **Seerr (Jellyseerr / Overseerr) Authenticated Proxy (`/Moonfin/Seerr/Config`, `/Moonfin/Seerr/Status`, `/Moonfin/Seerr/Validate`, `/Moonfin/Seerr/Api/{*path}`)**:
  - Injects the admin's `X-Api-Key` server-side, forwards methods/query/body, blocks path traversal, and strips `Set-Cookie`/credential headers from responses.
- **TMDB, MDBList & Discovery Proxy (`/Moonfin/MdbList/*`, `/Moonfin/Tmdb/*`, `/Moonfin/CustomRows/Items`)**:
  - Proxies MDBList ratings & Watching Now, TMDB details/studio logos/reviews/episode & season ratings/person links/thumbs, and discovery rows.
  - Caches responses in plugin KV storage with timestamp-based TTL expiration (5m–7d).
- **Server Broadcast / Messages (`/Moonfin/Messages`, `/Moonfin/Admin/Messages`, `/Moonfin/Broadcast`)**:
  - Serves admin-configured broadcast notices and stored announcements filtered by audience (`all`, `admins`, `users`).
- **Dashboard Configuration UI**: Ships an embedded Jellyfin-compatible HTML/JS configuration page (`moonfin-config`).

---

## Building the `.wasm` Artifact

Prerequisites:
- [Rust / rustup](https://rustup.rs/) (`rust-toolchain.toml` automatically installs Rust `1.100.0` and the `wasm32-wasip2` target).

### Linux / macOS
```bash
./build.sh
# Output: dist/ferrofin_plugin_moonfin.wasm
```

### Windows / Manual Cargo
```powershell
cargo build --release --target wasm32-wasip2
# Output: target/wasm32-wasip2/release/ferrofin_plugin_moonfin.wasm
```

### Running Unit Tests
```bash
cargo test
```

---

## Installing into Ferrofin

1. Copy the compiled `.wasm` component into Ferrofin's `plugins/` directory:
   ```bash
   cp target/wasm32-wasip2/release/ferrofin_plugin_moonfin.wasm {ferrofin_data_dir}/plugins/
   ```
2. Restart the Ferrofin server.
3. Open **Dashboard → Plugins** in Ferrofin's web UI and ensure **Moonfin** (`8f4e2a91-6c3d-4b7e-9a12-5d8f3e1b7c04`) is enabled.

> **Note on Private/LAN Hosts (e.g., local Seerr):**
> `Cargo.toml` declares `egress = ["*"]` for public hosts (`api.themoviedb.org`, `api.mdblist.com`, and public Seerr URLs). If your Seerr instance runs on a private/LAN IP or loopback address, add the plugin GUID (`8f4e2a91-6c3d-4b7e-9a12-5d8f3e1b7c04`) to `FERROFIN_WASM_PRIVATE_HTTP_ALLOW` in your Ferrofin server configuration.

---

## Configuring Admin Settings

1. Go to **Dashboard → Plugins → Moonfin → Settings**.
2. Toggle features (`enableSettingsSync`, `enableSeerr`, `enableMdbList`, `enableTmdb`, `enablePinProtection`, `enableServerMessages`).
3. Enter your server-side API keys (`seerrUrl`, `seerrApiKey`, `mdblistApiKey`, `tmdbApiKey`). These secrets stay on the server and are never exposed to clients.
4. Optionally configure a **Server Broadcast Notice** and **Default User Settings (JSON)**, then click **Save**.

---

## Verifying Connection in Moonfin Mobile

1. Sign in to your Ferrofin server in the **Moonfin** mobile app.
2. Open **Settings → Plugin / Server Sync** (or check the server status indicator).
3. Moonfin will query `/Moonfin/Ping` (under Ferrofin's `/Plugins/8f4e2a91-6c3d-4b7e-9a12-5d8f3e1b7c04/web/...` plugin space or `/Moonfin/*` if routed) and register as **Connected**, enabling Settings Sync, Seerr, Ratings, PIN lock, and Server Messages according to your admin configuration.

