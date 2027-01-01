# Application compatibility

BabelColor CT&A passed Spot, Emission and Ambient checks with both i1Pro and i1Pro 2 in XRGA and non-XRGA modes on x86 and x64. Available workflows depend on the instrument and the modes exposed by the original SDK.

Close the CT&A measurement window before switching between XRGA and non-XRGA. Switching modes with the measurement window open can cause CT&A to report that it cannot detect the instrument.

| Application | SDK integration |
| --- | --- |
| BabelColor CT&A V6 | Application-local x86 or x64 SDK. The selected XRGA mode determines the SDK family. |
| BabelColor PatchTool 7 | Application-local x86 or x64 SDK. |
| X-Rite i1Profiler | Compatible across the i1Profiler versions supporting i1Pro 2, from the earliest to the last supported release. Shared x86 SDK loaded by X-Rite Device Services. [Device detection setup](#x-rite-device-detection). |
| X-Rite i1Diagnostics | Shared XRGA SDK loaded by X-Rite Device Services. [Device detection setup](#x-rite-device-detection). |
| Pantone Color Manager | Shared SDK loaded by X-Rite Device Services. [Device detection setup](#x-rite-device-detection). |
| EFI Fiery Color Profiler Suite 3 and newer | Older releases use a 32-bit SDK (including the shared EFI ES-1000 Service SDK in version 3); newer releases migrated to a 64-bit XRGA SDK loaded by EFI Measurement Service. |
| ONYX Thrive 19 | XRGA x64 SDK in the application installation. |
| Roland VersaWorks 7 | XRGA x64 SDK in the application installation. |
| CHROMiX Curve4 | Application-local SDK. |
| CHROMiX ColorThink 4 | Application-local SDK. |

ProfileMaker Professional 5.0.10 and its bundled applications have been confirmed with the Legacy proxy. They use the local `EyeOne.dll` and require [X-Rite device detection](#x-rite-device-detection).

See [Windows application paths](application-paths.md) for DLL locations and [installation](installation.md) for shared service and driver setup.

## X-Rite device detection

After installing the USB driver, close the measurement application and connect one instrument. Select the application in OpenUSBIO Manager and choose **Configure X-Rite device detection** at the top of its panel. Repeat this step after changing the USB driver or port. [Setup instructions](installation.md#install-with-openusbio-manager)

## Automated instrument checks

X-Rite i1Diagnostics is the recommended tool for a quick XRGA instrument check. Its automated sequence checks device detection, the instrument button and calibration, then runs Emission, Spot and Zebra Ruler checks where available. Complete [X-Rite device detection](#x-rite-device-detection) before running the sequence. Use BabelColor CT&A in non-XRGA mode to validate the Legacy SDK.
