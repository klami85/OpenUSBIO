# Installation

Install OpenUSBIO with the Windows Manager or replace the SDK files by hand. Both methods use the original X-Rite SDK supplied with your measurement application. Download the appropriate ZIP from the [Download section](../README.md#download).

## Install with OpenUSBIO Manager

1. Download and extract the **OpenUSBIO Manager** ZIP. Run `OpenUSBIO-Manager.exe` from the extracted folder.
2. The Manager scans for applications and checks GitHub Releases. It includes a proxy package and downloads additional packages as needed. If automatic detection misses your EXE or DLL, use **Add manually**. Applications using the same EFI or X-Rite SDK appear together. Manage their shared proxy from any application in that group. See the [observed installation paths](application-paths.md).
3. Close the measurement application. Select it in the Manager and choose **Install** or **Update proxy**. The Manager keeps the original SDK and installs the matching proxy in its place.
4. Connect your instrument. If it needs a different USB driver, go to **Configuration → Install libusb driver**. Enable **Advanced** to see the WinUSB alternative for i1pro2. If Zadig is missing, choose Download Zadig or Import Zadig. The Manager verifies Zadig before opening it. Select your instrument and assign the [USB driver](#choose-a-usb-driver) in Zadig.
5. Reopen the measurement application normally and check that it detects the instrument and can take a measurement. The Manager does not need to be running. If you experience problems, reopen the Manager to check the proxy installation and USB driver.

The version list shows **Stable** or **Pre-release** for GitHub releases and **Dev** for manually imported ZIPs. **Bundled** ships with the Manager, **Local** is available offline and **Download** requires an internet connection. Use **Import ZIP** once to reuse a package across compatible applications. Import only packages you trust.

For ProfileMaker, i1Profiler, i1Diagnostics and Pantone Color Manager, close the application, connect one instrument and choose **Configure X-Rite device detection** at the top of the selected application. Approve the Windows administrator prompt. Repeat after changing the USB driver or port. The setting is per device instance. On libusb-win32 1.4.0.0 the X-Rite GUID goes first because the driver publishes only the first entry. On WinUSB the X-Rite GUID is added alongside the existing interface.

For the shared X-Rite SDK, the Manager ends the XRDD process before changing the DLL and leaves the automatic restart to Windows. For the shared EFI SDK, it temporarily stops **EFI Measurement Service** if running and starts it again afterward.

For older EFI applications, the Manager closes ES1000Server.exe and ES1000Service.exe in the shared EFI ES-1000 Service directory before replacing libraries. These processes may restart automatically.

The Manager checks the DLL architecture and looks for characteristic measurement and detection functions. It blocks unrelated files. For an unfamiliar SDK or a DLL smaller than 1 MiB, review the warning before choosing **Install anyway**. If the application fails to start, use **Uninstall** in the Manager to restore the original library.

On some EFI installations, `EFIMeasurementServer.exe` also runs in your Windows session and keeps the SDK loaded after Fiery closes. If the Manager reports this process, close it before retrying and reopen Fiery after the proxy change.

When installing a proxy, the Manager saves an extra copy in the application's SDK folder. If an application update or reinstall replaces the proxy with a new SDK DLL, **Reinstall…** asks before archiving the previous backup as a separate `.bak` file, backs up the new SDK and can restore the last installed OpenUSBIO version offline. The Manager also keeps a copy of the libusbK runtime when it installs that runtime. Uninstall restores only the listed libraries and keeps shared runtime files while another proxy needs them. See [Manager backup files](../manager/README.md#local-backup-files).

If only one of several proxy DLLs is replaced, the Manager shows **Proxy needs repair**. **Reinstall** and **Uninstall** delete `OpenUSBIO.ini` by default, including local edits. Select **Keep settings** in the confirmation dialog to preserve it. This option appears only when the file exists. Uninstall keeps settings while another proxy still uses the same folder.

Choose **Uninstall** to keep the new SDK in place and clean up the remaining OpenUSBIO files.

## Install manually

1. Close the measurement application. In its installation folders, find the original X-Rite SDK DLL it uses. This may be in a separate folder from the EXE.
2. Download and extract the **Manual installation** ZIP. Choose the variant matching the DLL and the architecture of the process that loads it. Rename the original DLL in place as shown below. Keep it beside the proxy.

| Manual ZIP variant | Original DLL and proxy filename | Rename the original to |
| --- | --- | --- |
| `XRGA-x86` | `i1Pro.dll` | `OpenUSBIO_original32.dll` |
| `XRGA-x64` | `i1Pro64.dll` | `OpenUSBIO_original64.dll` |
| `Legacy-x86` | `EyeOne.dll` | `OpenUSBIO_legacy_original32.dll` |
| `Legacy-x64` | `EyeOne64.dll` | `OpenUSBIO_legacy_original64.dll` |

3. Copy the OpenUSBIO files from the matching variant into the folder that contained the original SDK DLL. Put the proxy DLL under the original filename and copy the matching libusbK runtime alongside it.
4. Connect your instrument and open [Zadig](https://zadig.akeo.ie/). Choose **Options → List All Devices**, then select **EyeOne** in the device list. Confirm that the **USB ID** is `0971:2000` before installing the [USB driver](#choose-a-usb-driver). If the instrument already uses the selected driver, keep it.
5. If the application uses X-Rite Device Services, complete the [X-Rite device detection setup](#configure-x-rite-device-detection-manually) below.
6. Reopen the application and check that it detects the instrument and can take a measurement.

To restore the original SDK, close the application, move the proxy DLL out of the SDK folder and rename the backup to the original DLL filename.

### Configure X-Rite device detection manually

X-Rite Device Services (XRDD), used by i1Profiler, i1Diagnostics and Pantone Color Manager, requires the X-Rite USBIO interface GUID `{989D6515-E122-4442-A357-751457F102A5}` to be registered for the instrument. ProfileMaker also requires this GUID. Repeat setup after changing USB ports or drivers.

After assigning libusb-win32 1.4.0.0 or WinUSB, close the measurement application and connect one instrument. Open PowerShell as administrator in the extracted ZIP folder and run:

```powershell
.\set_legacy_interface.ps1
```

Reconnect the instrument when prompted. Repeat this setup after changing the USB driver or port.

## Choose a USB driver

- **libusb-win32 1.4.0.0 (`libusb0.sys`)** is recommended for **i1pro and i1pro2**. It works with both ArgyllCMS and X-Rite SDK applications.
- **WinUSB (`WinUSB.sys`)** is an alternative for **i1pro2 only**, with X-Rite SDK applications using OpenUSBIO.

Assign one driver to the instrument. In Zadig, check that the selected device is your spectrophotometer before applying the change.

If libusbK is missing, expand Configuration and select **Download missing libraries**. This action is available even after initial setup. Reinstall the affected application's proxy to deploy the correct x86 or x64 runtime. WinUSB does not require libusbK.
