# Pinned GPUI Linux platform source

Pion patches Apache-2.0 `gpui-pre-linux` 0.3.10 (Zed `08cbb88a152c3751a43e853425a70e9f631a5918`, upstream crate SHA-256 `7c6ffd2dce7b75cce0bb3382994912f84c2a05389a4a236bb8bd72cb098fc083`). See `LICENSE-APACHE` and `NOTICE`. The application patch resolves the same version from this directory; no Cargo cache edits or additional dependency versions are needed.

## File inventory

- `Cargo.toml`: upstream normalized crate manifest. The authoritative lockfile is `../gpui/Cargo.lock`.
- `LICENSE-APACHE`: upstream license; the repository's archive inventory lists no upstream NOTICE for this crate. `NOTICE` records provenance and local modifications.
- `src/gpui_linux.rs`, `src/linux.rs`, `src/linux/wayland.rs`: crate/module entry points, with Pion's Wayland Composer API exported.
- `src/linux/wayland/{client.rs,clipboard.rs,clipboard/composer_offer.rs}`: scoped Ctrl+V capability, selection lifetime tracking, asynchronous bounded transfer and URI parsing.
- Remaining `src/`: upstream platform implementations, including X11/headless sources to preserve declared feature targets. No registry metadata, extra manifests, nested lockfile, build artifacts or copied dependencies.

## Transfer behavior

Only the focused interactive Composer's Paste action during a Wayland Ctrl+V key dispatch claims the new read. One transfer per window can be pending; held-key repeats are consumed. The receive FD is nonblocking and the foreground task yields so the existing calloop `WaylandSource` can flush the request and dispatch clipboard events. A four-second deadline bounds the local transfer, including any fallback. A changed selection or keyboard leave invalidates the captured offer. No clipboard polling, synchronous fallback or cache population is needed.

The reader prefers GNOME/MATE copied-files or `text/uri-list` (128 KiB, up to 32 local UTF-8 absolute file URIs), then `image/png` or JPEG-only `image/jpeg` (8 MiB), then one UTF-8 text target (1 MiB, CRLF normalized). Malformed lists are rejected as a unit; plain text never supplies file paths. Failed transfers can fall through within the remaining deadline. Encoded images go to the existing private import lane for validation; an image rejected by that lane does not trigger another read. `cut` is treated as a copy. The primary selection, drag/drop and legacy save-PNG action retain their own behavior.
