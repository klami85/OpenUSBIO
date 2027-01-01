# Optional library configuration

The proxy loads the default original SDK from its own directory. A locally created `OpenUSBIO.ini` in that directory can select another filename under `[SDK]`. The value must be a sibling DLL filename.

| Proxy | Key | Default original SDK |
| --- | --- | --- |
| `i1Pro.dll` | `OriginalLibrary32` | `OpenUSBIO_original32.dll` |
| `i1Pro64.dll` | `OriginalLibrary64` | `OpenUSBIO_original64.dll` |
| `EyeOne.dll` | `LegacyOriginalLibrary32` | `OpenUSBIO_legacy_original32.dll` |
| `EyeOne64.dll` | `LegacyOriginalLibrary64` | `OpenUSBIO_legacy_original64.dll` |

Each proxy reads only the key for its SDK family and architecture. If the file or key is missing, or the value is blank, the proxy uses the default filename shown above.

## OpenUSBIO.ini example

The following example shows all four defaults. Keep only the entries you want to change. Use filenames without directory paths.

```ini
[SDK]
OriginalLibrary32=OpenUSBIO_original32.dll
OriginalLibrary64=OpenUSBIO_original64.dll
LegacyOriginalLibrary32=OpenUSBIO_legacy_original32.dll
LegacyOriginalLibrary64=OpenUSBIO_legacy_original64.dll
```
