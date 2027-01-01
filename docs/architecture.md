# Architecture and build

The application loads a local SDK proxy under the original DLL name. The proxy loads the original X-Rite SDK from the same directory and preserves its export contract. Windows USBIO calls from the SDK are translated to the backend bound to the instrument. Device discovery checks the instrument identity and active USB service. An existing native USBIO binding can continue through the original SDK path.

The original SDK processes measurements. The transport preserves endpoint direction, byte counts, independent asynchronous reads and cancellation. Supported calibration writes are overlaid in process memory for the lifetime of the device session. See the [USBIO ABI](usbio-abi.md) and [instrument protocol](i1pro-protocol.md).

| SDK family | x86 proxy | x64 proxy | Source |
| --- | --- | --- | --- |
| XRGA | `i1Pro.dll` | `i1Pro64.dll` | `src/xrga_proxy` |
| Legacy (non-XRGA) | `EyeOne.dll` | `EyeOne64.dll` | `src/legacy_proxy` |

Shared services and their SDK locations are listed in [Windows application paths](application-paths.md). The optional [library settings](proxy-configuration.md) select a different local original SDK filename.

## Build for Windows

Install CMake 3.20 or newer and Visual Studio with the Desktop development with C++ workload, including MASM and a Windows SDK.

```powershell
cmake -S . -B build-x86 -A Win32 -DOPENUSBIO_BUILD_XRGA=ON -DOPENUSBIO_BUILD_LEGACY_X86=ON
cmake --build build-x86 --config Release
ctest --test-dir build-x86 -C Release --output-on-failure

cmake -S . -B build-x64 -A x64 -DOPENUSBIO_BUILD_XRGA=ON -DOPENUSBIO_BUILD_LEGACY_X64=ON
cmake --build build-x64 --config Release
ctest --test-dir build-x64 -C Release --output-on-failure
```

The [Manager build guide](../manager/README.md) includes packaging instructions.

## Independent Windows releases

- `windows.yml`: build, test and package the four production proxies only; version from CMake, artifact `OpenUSBIO-Proxy-Windows-VERSION`.
- `manager.yml`: build and test Rust Manager only; version from Cargo, verified offline proxy pinned in `packaging/bundled-proxy-tag.txt`, artifact `OpenUSBIO-Manager-Windows-VERSION`.
- `publish.yml`: select component, version and successful main-branch CI run ID. Publishes the already verified ZIP with tag `proxy-vVERSION` or `manager-vVERSION`; does not rebuild. Existing historic `vVERSION` releases remain valid.

Change the pin only when intentionally updating the Manager's bundled offline proxy. The Manager downloads newer published stable proxies independently.
