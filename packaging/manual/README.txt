OpenUSBIO — manual installation on Windows

1. Close the measurement application and extract this ZIP to a separate folder.
2. Install a compatible USB driver. If your instrument already uses the
   desired driver, skip this step.

   We recommend using Zadig (https://zadig.akeo.ie/). Connect your instrument,
   open Zadig and choose Options > List All Devices. Select EyeOne and verify
   that the USB ID is 0971:2000. If it differs, stop and check the device.

   Select the driver and click Install Driver or Replace Driver:
   - libusb-win32 1.4.0.0 (recommended for i1Pro and i1Pro 2)
   - WinUSB (alternative for i1Pro 2 only)

3. Select the variant that matches the original SDK DLL loaded by the application.
   The SDK folder can be separate from the EXE folder.
4. Before copying any files, rename the original DLL in its current folder:

   Variant      Original DLL   Rename the original to
   XRGA-x86     i1Pro.dll      OpenUSBIO_original32.dll
   XRGA-x64     i1Pro64.dll    OpenUSBIO_original64.dll
   Legacy-x86   EyeOne.dll     OpenUSBIO_legacy_original32.dll
   Legacy-x64   EyeOne64.dll   OpenUSBIO_legacy_original64.dll

   If the backup filename already exists, preserve it and check the existing
   installation before proceeding.
5. Copy the proxy DLL and the matching libusbK DLL from the selected variant
   into the SDK folder. Keep the proxy DLL under the original SDK filename.

For applications using X-Rite Device Services (XRDD.exe), such as i1Profiler, configure
device detection after assigning libusb-win32 1.4.0.0 or WinUSB. With one
instrument connected and the application closed, open PowerShell as
administrator in the extracted ZIP folder and run .\set_legacy_interface.ps1.
Repeat after changing the USB driver or port.

To restore the original SDK, close the measurement application, move the
proxy DLL out of the SDK folder, and rename the backup to the original
filename shown in the table.

See LICENSE for the OpenUSBIO license and NOTICE.txt for warranty and
liability information. Third-party notices are in licenses.
Follow the installation guide for driver requirements and how to restore it:
https://github.com/klami85/OpenUSBIO/blob/main/docs/installation.md
