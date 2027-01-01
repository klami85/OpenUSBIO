# Windows application paths

These are observed installation locations. The installer, application release and Windows architecture can change the paths. When adding an application manually, select its EXE and the SDK DLL actually loaded by the measuring process.

| Application | Executable | SDK DLL location |
| --- | --- | --- |
| BabelColor CT&A | `%ProgramFiles%\BabelColor\CT&A_V6\CTA.exe` (x64) or the same path under `%ProgramFiles(x86)%` (x86) | Beside the EXE. XRGA uses `i1Pro64.dll` or `i1Pro.dll`. Legacy uses `EyeOne64.dll` or `EyeOne.dll`. |
| BabelColor PatchTool | `BabelColor\PatchTool_V7\PTool.exe` under the applicable Program Files directory | Beside the EXE. The name depends on the selected XRGA or Legacy SDK and process architecture. |
| EFI Color Verifier Stand-Alone | `EFI\EFI Color Verifier Stand-Alone\EFIColorVerifier.exe` under Program Files (x86) | Prefer the shared SDK in `Common Files\EFI\EFI ES-1000 Service` over a local EyeOne wrapper. |
| EFI Fiery Color Profiler Suite 3 | x86 application | `%CommonProgramFiles(x86)%\EFI\EFI ES-1000 Service` (leave the local forwarding DLL intact). |
| X-Rite ProfileMaker Professional | `X-Rite\ProfileMaker Professional*\ProfileMaker.exe` and its bundled tools | `EyeOne.dll` beside the executables; confirmed with OpenUSBIO 0.6.3. [X-Rite device detection](application-compatibility.md#x-rite-device-detection) is required. |
| EFI Fiery Color Profiler Suite 5.4, 5.8 and 5.9 | `%ProgramFiles%\Fiery\Fiery Color Profiler Suite\Fiery Color Profiler Suite.exe` | `%CommonProgramFiles%\EFI\EFI Measurement Service\i1ProSDK\i1Pro64.dll` |
| CHROMiX Curve4 | `Curve4*.exe` in the Curve4 installation root under `CHROMiX` | Look in `libs` under the installation root. Confirm the DLL used by your release. |
| CHROMiX ColorThink 4 | `%ProgramFiles(x86)%\CHROMiX\ColorThink 4\ColorThink 4.exe` | `i1Pro64.dll` beside the EXE. The EXE and SDK are 64-bit. |
| Roland VersaWorks | `VersaWorks.exe` or `Roland VersaWorks.exe` in the program's installation tree | `i1Pro64.dll` in the 64-bit VersaWorks 7 release. |
| ONYX Thrive | The installation root and its `Server` subdirectory contain ONYX executables, for example `C:\Thrive19\Server\postershop.exe`. | `C:\Thrive19\CDevs\i1Pro64.dll` in Thrive 19. |
| X-Rite i1Profiler | `X-Rite\i1Profiler\i1Profiler.exe` under Program Files | `%ProgramFiles(x86)%\X-Rite\Devices\i1pro\i1Pro.dll`. |

## Shared measurement SDKs

- **EFI Measurement Service** (also seen as `EFIMeasurementServer.exe`) uses the DLL in the `i1ProSDK` subfolder. Leave the similarly named `i1Pro64.dll` in the parent folder in place.
- **X-Rite Device Services Manager** (`xrdd.exe`) uses the DLL in `X-Rite\Devices\i1pro`.

The Manager lists these SDKs separately when present. Changes to a shared SDK affect every application that loads it. The Manager ends the XRDD process before changing the X-Rite SDK and relies on Windows service recovery. It temporarily stops the running EFI service and starts it afterward.
