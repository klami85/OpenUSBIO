# OpenUSBIO Beta

**OpenUSBIO is a USB driver compatibility layer for the X-Rite i1Pro and i1Pro 2 families and their OEM variants.** It lets existing applications use these instruments with compatible third-party USB drivers on modern versions of Windows 11 (25H2, 26H1 and newer), where Windows driver signing policy can block the original drivers.

![OpenUSBIO transport diagram](docs/images/how-it-works.svg)

## Download

The [releases page](https://github.com/klami85/OpenUSBIO/releases) lists available Windows packages. The Manager package installs and removes the proxies. It includes an offline application catalog and checks for catalog updates independently of Manager and proxy releases. The manual package contains the same four proxies and their USB runtimes. See the [installation guide](docs/installation.md) and [application compatibility list](docs/application-compatibility.md).

**Windows SmartScreen.** On first launch, Microsoft Defender SmartScreen may stop a new Manager release and show an unrecognized app warning if that version has little download history. [How SmartScreen reputation works](https://learn.microsoft.com/windows/apps/package-and-deploy/smartscreen-reputation)

Download the ZIP from the releases page above and compare its SHA-256 checksum with the checksum shown for that release asset. If the checksums differ or Windows reports a specific threat, stop and [report it on GitHub](https://github.com/klami85/OpenUSBIO/issues).

![OpenUSBIO Manager](docs/images/printscreen.webp)

## Why does OpenUSBIO exist?

X-Rite ended support for the older, yet still very popular i1Pro 2 family after replacing it with the i1Pro 3. No more driver updates, no more i1Profiler support. Fair enough. That’s the cost of progress. [X-Rite’s end-of-life notes](https://www.xrite.com/service-support/i1pro-2-eol-notes-compatibility-issues-with-windows-11-macos)

A little over a year later, Microsoft tightened its driver-signing rules on newer versions of Windows 11 (25H2, 26H1 and later). Once the new driver policy is enforced, Windows blocks the old X-Rite USB driver. After a Windows update, perfectly good spectrophotometers suddenly stopped working with the software people had been using for years. [Microsoft’s Windows Driver Policy](https://support.microsoft.com/en-us/windows/hardware/drivers/the-windows-driver-policy)

When Windows blocked the driver, users of other applications that rely on the X-Rite SDK lost access to their instruments too. Think EFI Fiery Color Profiler Suite, GMG ProofControl, Mimaki Profile Master, Roland VersaWorks, ONYX RIPs, SAi Flexi, Wasatch RIP, CHROMiX Curve, Pantone Color Manager, BabelColor CT&A, BabelColor PatchTool, and so on.

I decided to make it work again with a different USB driver. ArgyllCMS got these instruments working in its own ecosystem years ago. I knew it could be done, so I did it for X-Rite SDK applications too.

## Windows drivers and security

OpenUSBIO is designed to work with compatible USB drivers while Secure Boot, driver signature enforcement and Memory Integrity (HVCI) remain enabled. Microsoft recommends checking for a compatible update first and describes the risks of turning off Memory Integrity. [Microsoft driver compatibility guidance](https://support.microsoft.com/en-us/windows/hardware/drivers/a-driver-can-t-load-on-this-device)

- **libusb-win32** is recommended for i1Pro and i1Pro 2. It works with ArgyllCMS and with X-Rite SDK applications through OpenUSBIO. The bundled user-mode libusbK library connects the proxy to the Windows `libusb0` driver. [ArgyllCMS](https://www.argyllcms.com/) · [libusbK](https://github.com/mcuee/libusbk)
- **Microsoft WinUSB** is an alternative for i1Pro 2 when using X-Rite SDK applications through OpenUSBIO. [Microsoft WinUSB documentation](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/introduction-to-winusb-for-developers)

<table>
  <thead>
    <tr><th></th><th colspan="2" align="center">Drivers</th></tr>
    <tr><th>Instrument</th><th>libusb-win32</th><th>Microsoft WinUSB</th></tr>
  </thead>
  <tbody>
    <tr><td>Windows USB driver</td><td>libusb0.sys 1.4.0.0 (recommended)</td><td>WinUSB.sys (built into Windows)</td></tr>
    <tr><td>i1Pro / ES-1000</td><td>Supported</td><td>Unsupported</td></tr>
    <tr><td>i1Pro 2 / ES-2000</td><td>Supported</td><td>Supported</td></tr>
  </tbody>
</table>

## Compatibility

i1Pro and i1Pro 2 spectrophotometers passed tests with compatible alternative USB drivers in X-Rite i1Diagnostics and selected applications, including X-Rite i1Profiler, EFI Fiery Color Profiler Suite, BabelColor PatchTool and CT&A, CHROMiX ColorThink, Pantone Color Manager, Roland VersaWorks, and ONYX Thrive. Testing covers recent applications as well as older releases, including Fiery Color Profiler Suite 3 and the i1Profiler releases supporting i1Pro 2. Available measurement modes depend on the instrument, SDK and application. Use only one connected spectrophotometer and one measurement application at a time.

Other older application versions are expected to work if they use a compatible SDK, though compatibility still needs to be confirmed. If the Manager does not detect an older version, use **Add manually** to select its SDK DLL or follow the manual proxy installation steps. See [application compatibility](docs/application-compatibility.md), [SDK paths](docs/application-paths.md), and [manual installation](docs/installation.md#install-manually).

### Measurement validation

Comparative measurements with an i1Pro 2 in XRGA M0 mode using the original X-Rite USB driver and OpenUSBIO using the libusb-win32 driver and libusbK runtime, including OEM repeatability tests with recalibration between sessions, showed colorimetric agreement comparable to the instrument's natural measurement variability in this configuration.

### Optional SDK configuration

To load an original SDK DLL with a different filename, place `OpenUSBIO.ini` next to the proxy. Each proxy reads one key in the `[SDK]` section for its SDK family and architecture. See the [OpenUSBIO.ini example](docs/proxy-configuration.md#openusbioini-example).

## Development

- [Application compatibility](docs/application-compatibility.md)
- [Changelog](CHANGELOG.md)
- [Security policy](SECURITY.md)

- [Build and architecture](docs/architecture.md)
- [USBIO ABI and interface GUIDs](docs/usbio-abi.md)
- [Instrument endpoints and protocol](docs/i1pro-protocol.md)
- [OpenUSBIO Manager](manager/README.md)

## Support the project

OpenUSBIO is a community-driven project intended to remain free and open source.

Developing and testing hardware compatibility takes time, equipment and resources. If OpenUSBIO helped you keep your measurement instrument working, consider supporting its development with a small voluntary contribution.

Your support helps cover the costs of test equipment, development and ongoing maintenance. Contributions are entirely voluntary and do not provide additional features, priority support or any other benefits in return.

All features are available free of charge. Bug reports, hardware testing and spreading the word are equally welcome.

**Keep good hardware alive — and perhaps [buy us a coffee! ☕](https://buymeacoffee.com/OpenUSBIO)**

Report bugs and compatibility results with the OpenUSBIO version, instrument model, Windows version, application version and steps to reproduce the issue. [GitHub Issues](https://github.com/klami85/OpenUSBIO/issues)

## Acknowledgments

Special thanks to Graeme Gill, author of [ArgyllCMS](https://www.argyllcms.com/). His open-source instrument drivers and documentation helped us understand the i1Pro USB protocol and EEPROM layout. We also examined USB traffic with Wireshark and SDK calls with API Monitor.

OpenAI Codex and ChatGPT greatly assisted with development, testing, and documentation.

## Interoperability and intellectual property

OpenUSBIO is an independent interoperability project based on observed interface behavior and documented USB technologies. OpenUSBIO translates USB communication between the X-Rite SDK and the alternative USB driver. The original X-Rite SDK supplied with the measurement application remains responsible for measurement algorithms. OpenUSBIO packages contain the compatibility layer and its runtime dependencies. [Distribution notice](packaging/NOTICE.txt)

Articles 1(2), 5(3) and 6 of EU Directive 2009/24/EC address the principles underlying software interfaces, observation and testing by authorized users, and the conditions for decompilation needed to achieve interoperability. [Directive 2009/24/EC](https://eur-lex.europa.eu/eli/dir/2009/24/oj/eng)

Users need a licensed copy of the original application and SDK. OpenUSBIO does not unlock licensed features.

The project is independent of X-Rite, EFI and Calibrite. Product names identify compatible equipment and software. All trademarks and proprietary technologies belong to their respective owners.

## Disclaimer

OpenUSBIO is provided **AS IS**. The warranty disclaimer and limitations of liability, including for data loss, incorrect measurements and interrupted production, are set out in sections 15–17 of the license. [GNU General Public License](LICENSE)

Before using OpenUSBIO in production, verify your measurement workflow on a non-production system, back up the original libraries and test the rollback procedure. Apply updates outside active production after verifying them on the test system.
