# OpenUSBIO Manager

The Manager finds application and shared SDK installations, verifies proxy variants and keeps original SDK backups. It supports offline proxy packages and verified downloads from GitHub Releases. See [installation](../docs/installation.md) for driver setup and application use.

## Local backup files

- `*.dll.openusbio-known` stores the last proxy version installed by the Manager. **Reinstall…** can restore that version offline if an application update replaces the proxy.
- `OpenUSBIO.manager.libusbK-*.dll` records the copy of the libusbK runtime installed by the Manager. It is used for runtime repair and safe removal during uninstallation.
- `OpenUSBIO_*original*.dll` stores the vendor SDK that the proxy loads and the Manager restores during uninstallation.

## Build

From the repository root, using stable Rust with the Windows MSVC toolchain and the C++ build tools:

```powershell
cargo build --locked --release --manifest-path manager/Cargo.toml
```

The executable is `manager/target/release/openusbio-manager-gui.exe`.

## Windows packages

Manager and proxy versions are independent. Manager CI verifies the pinned proxy ZIP or builds the pinned version from matching sources when no release exists yet. See [Windows releases](../docs/releases.md). To package locally, run `tools/New-OpenUSBIOManagerPackage.ps1` with the Manager executable, a verified manual proxy ZIP, the two component versions and a fresh output directory. The offline Manager ZIP includes the four proxy DLLs, both libusbK runtimes, translations and a SHA-256 manifest.

The Manager checks and caches the latest stable proxy release on startup. It does not update installed applications without confirmation. **Import ZIP…** accepts trusted local proxy or Manager packages, including supported Actions archives. Manual ZIPs use `Legacy-x86`, `Legacy-x64`, `XRGA-x86` and `XRGA-x64`. Manager ZIPs use the same directories under `proxy/`. Installation copies an optional `OpenUSBIO.ini` only when missing. Use **Keep settings** to retain it during reinstallation or removal.

Manager checks the SDK architecture and a small set of characteristic exports before installation or update. Unrecognized but plausible SDK versions require confirmation; this is not a guarantee of compatibility. If an application replaces the SDK, confirm the change to archive the previous backup as `OpenUSBIO_*original*.dll.<SHA256>.bak`. The active backup then holds the new SDK. Uninstall affects the listed DLLs only. Shared runtime files remain while another proxy needs them.

The Manager stores preferences and its verified download cache in `%LOCALAPPDATA%\OpenUSBIO-Manager`. The proxy runs after the Manager exits.

### Application catalog

The offline package contains `applications.json`. Manager checks the production repository for a newer catalog before startup/rescan and retains the latest valid copy in local application data. To add an application that uses a local SDK, add an entry with `kind: "local"`, executable names (an optional suffix wildcard before .exe), product-name fragments, optional parent-directory prefixes, and SDK directories relative to the executable. Use `default_paths` for verified EXE paths relative to `program-files` (both architectures) or `system-drive`. A successful default EXE and SDK match skips fallback discovery for that product unless `multiple_installations` is `true`. Existing catalogs without default paths continue using fallback discovery. Add a scan root for installations without a registry entry or shortcut; its optional `applications` list identifies the rules it searches. Bump `revision` for every change; keep `schema_version` unchanged for compatible edits. Shared SDK/service behavior remains in Manager code.

## Removing an application from the list

**Remove from list…** hides one installation from future scans. If a proxy is present, review the listed libraries before confirming **Uninstall and remove**. Removing a shared proxy affects all applications using it. The application itself stays installed. Use **Add manually…** to restore the entry. Exclusions are stored in `%LOCALAPPDATA%\OpenUSBIO-Manager\hidden.json` independently of catalog updates.

## Licenses

Open `licenses/THIRD-PARTY-NOTICES.html` in a browser to look up a component, its version and its license offline. The Manager uses a system font supplied by Windows. Keep the entire `licenses` folder with the executable.
