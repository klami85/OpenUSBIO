# Legacy EyeOne SDK frontends

The x86 and x64 proxies load an original EyeOne SDK from the same directory. The checked-in export contract is based on version 3.4.3.135; other builds are not blocked, but compatibility is unconfirmed. Exports are resolved by name. The export lists under `src/legacy_proxy` define 531 exports at ordinals 3 through 533 for each architecture. The x86 frontend preserves decorated symbols where present. The x64 frontend uses Windows x64 forwarding thunks.

SDK initialization installs process-local USBIO adapters and a SetupAPI device-discovery adapter. The transport selects the backend from the active USB service. libusb-win32 uses the matching libusbK runtime.

The Legacy session handles configuration, measurement control, spectral and button reads, and bounded EEPROM operations. C4 EEPROM reads use an eight-byte request. Supported C3 usage-log writes are applied to a session-local overlay. Measurements use bulk IN endpoint `0x82` and button events use interrupt IN endpoint `0x84`.

See the [build instructions](architecture.md#build-for-windows), [USBIO ABI](usbio-abi.md) and [instrument protocol](i1pro-protocol.md).
