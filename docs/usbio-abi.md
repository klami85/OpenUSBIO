# Windows USBIO ABI

The i1Pro instrument family uses USB VID/PID `0971:2000`. The identifiers below are Windows device-interface classes. See the [instrument protocol](i1pro-protocol.md) for USB endpoints and vendor requests.

| Interface | GUID | Device discovery |
| --- | --- | --- |
| X-Rite USBIO | `{989D6515-E122-4442-A357-751457F102A5}` | X-Rite Device Services (`XRDD`, `xrdd.exe`) requires this GUID to be registered on the instrument's Windows device instance for applications such as i1Profiler, i1Diagnostics and Pantone Color Manager. [X-Rite device detection setup](application-compatibility.md#x-rite-device-detection). |
| WinUSB | `{DEE824EF-729B-4A0E-9C14-B7117D33A8A17}` | — |
| libusb-win32 | `{247E32A0-32F9-11DF-AACC-0002A5D5C51B}` | — |

Applications that load the SDK directly use OpenUSBIO's proxy discovery and require no X-Rite GUID setup.

| IOCTL | Input bytes | Output bytes | Operation |
| --- | ---: | ---: | --- |
| `0x80942024` | 260 | 0 | Set configuration |
| `0x80942028` | 0 | 0 | Unconfigure |
| `0x80942032` | 18 | Variable | Class/vendor IN |
| `0x80942035` | 18 | Variable | Class/vendor OUT |
| `0x8094203C` | 0 | 8 | Get device parameters |
| `0x80942040` | 8 | 0 | Set device parameters |
| `0x80942050` | 0 | 776 | Get configuration information |
| `0x8094206C` | 0 | 12 | Get driver information |
| `0x80942078` | 1 | 0 | Bind logical handle to endpoint |
| `0x80942080` | 0 | 0 | Reset pipe |
| `0x80942084` | 0 | 0 | Abort pipe |
| `0x80942090` | 4 | 0 | Set pipe parameters |

The class/vendor IOCTLs use an 18-byte header. Header fields at offsets 0, 4 and 8 are little-endian 32-bit flags, type and recipient. Offset 12 contains request-type bits and offset 13 contains the request. Offsets 14 and 16 contain little-endian 16-bit value and index. The Win32 output-buffer argument carries the data phase for both directions.

The configuration request contains a four-byte header and 32 eight-byte interface settings. The configuration-information response contains two 32-bit counts at offset 0, 32 eight-byte interface entries at offset 8 and 32 sixteen-byte pipe entries at offset 264. Device parameters contain two little-endian DWORDs for options and the request timeout in milliseconds. Pipe flag `0x00010000` allows short transfers.

The driver-information response is the opaque 12-byte sequence `30 02 28 02 23 05 00 00 00 00 00 00`. Endpoint handles for spectral data, button events and ruler data are independent. Handles and overlapped I/O structures use the native process width.
