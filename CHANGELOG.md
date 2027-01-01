# Changelog

## Manager 0.7.1 Beta

- Group planned changes by SDK library and separate the settings choice from the file list.
- Use the Windows system font instead of bundling fonts. Proxy remains at 0.7.0.

## Manager and Proxy 0.7.0 Beta

- Choose Stable and Pre-release builds from GitHub. Manually imported packages appear as Dev and remain available offline.
- Show the planned SDK changes before administrator approval and report the result after rescanning.
- Use matching Legacy and XRGA folders in both ZIPs. Preserve existing OpenUSBIO.ini files.
- Clear interrupted XRGA EEPROM and LED sequences after a successful USB pipe abort or reset.

## Manager 0.6.8

- Import local proxy binaries without creating an INI file.
- Preserve the previous SDK backup after an application update and scope removal to the listed DLLs.
- Recognize older SDKs with a smaller measurement API and check application catalog changes in CI.
- Include dependency and font notices in the offline package. Proxy stays at 0.6.3.

## Manager 0.6.4 - Independent Windows releases

- Independent build, packaging and publication for Manager and proxy; Manager retains a pinned offline proxy.
- Cache the latest stable proxy on startup; support local ZIPs including Actions artifacts.
- Preserve existing INI on import; archive recognized settings on uninstall.
- Production proxy remains 0.6.3.

## 0.6.3 - Manager dialog improvements

- Unify dialog surfaces, spacing, headers, action buttons and warning panels in both themes.
- Simplify proxy confirmation messages and keep the compatibility report spacious.

## 0.6.2 — Compatibility and session fixes (2026-12-18)

- Warn rather than block unknown XRGA and Legacy SDK versions, and resolve Legacy exports by name.
- Detect ProfileMaker Professional and prioritize the shared x86 EFI SDK for older Fiery CPS releases.
- Isolate XRGA channel and EEPROM state by device session and install SDK hooks transactionally.

## 0.6.1 — Bug fixes and UI improvements (2026-12-15)

- Detect EFI Color Verifier Stand-Alone and the shared 32-bit EFI ES-1000 SDK. Close matching ES1000 processes during SDK replacement.
- Allow installation after confirmation for unrecognized EyeOne builds and warn about unusually small DLLs. Architecture and export checks still apply.

- Improve the compatibility report dialog with a wider layout, a larger description field and clearer result selection buttons.
- Add consistent title bars and close buttons to Manager dialogs.
- Clarify tested application compatibility, including legacy 32-bit EFI SDKs and newer 64-bit SDKs.
- Document comparative measurement validation and USB driver details; add a Manager screenshot to the README.

## 0.6.0 — 2026-12-14

- Support i1Pro and i1Pro 2 instruments through XRGA and Legacy proxies for 32-bit and 64-bit Windows applications.
- Provide a portable Manager with English and Polish interfaces, application discovery, device detection setup and offline reinstallation.
- Offer a manual installation package with driver setup instructions.
- Verify downloaded release archives with SHA-256 and compare numeric version components when checking for updates.
