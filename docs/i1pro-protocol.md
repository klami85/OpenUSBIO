# i1Pro and i1Pro 2 USB protocol

The protocol below describes communication with the instrument. The Windows SDK uses a separate [USBIO driver ABI](usbio-abi.md).

## USB endpoints on Rev. E

| Address | Direction | Transfer | Max packet (bytes) | Role |
|---|---|---|---:|---|
| 0x00 | Both | Control | See device descriptor | USB standard and vendor requests |
| 0x01 | OUT | Bulk | 64 | Unknown; no role established |
| 0x82 | IN | Bulk | 64 | EEPROM read data and raw spectral measurement data |
| 0x03 | OUT | Bulk | 32 | EEPROM write data/acknowledgment bytes; indicator LED sequence |
| 0x84 | IN | Interrupt | 8 | Instrument button, commonly one-byte application read |
| 0x85 | IN | Bulk | 64 | Zebra Ruler quadrature encoder stream |

## EEPROM capability fields

| Key | Argyll identifier | Interpretation |
|---|---|---|
| 0x0BC2 | key_capabilities | Base capability mask; Argyll checks nonzero intersection with 0x6000 for Ambient |
| 0x0BC4 | key_physfilt | Physical filter: 0x80 no filter, 0x82 UV filter |
| 0x044D | key_emis_coef | Emission calibration coefficients |
| 0x044E | key_amb_coef | Ambient calibration coefficients, used with emission coefficients; absent/short or -1 values may indicate no support |
| 0x2EE1 | key2_chip_id | Eight-byte chip identifier |
| 0x2EE2 | key2_capabilities | Rev. E capability mask (table below) |

### Rev. E capability mask (0x2EE2)

| Bit | Mask | Argyll identifier | Meaning |
|---:|---|---|---|
| 0 | 0x01 | I1PRO_CAP2_AMBIENT | Ambient measurement capability |
| 1 | 0x02 | I1PRO_CAP2_WL_LED | Wavelength-reference LED |
| 2 | 0x04 | I1PRO_CAP2_UV_LED | UV illumination LED |
| 3 | 0x08 | I1PRO_CAP2_ZEB_RUL | Zebra Ruler sensor |
| 4 | 0x10 | I1PRO_CAP2_IND_LED | User indicator LEDs |
| 5 | 0x20 | I1PRO_CAP2_UV_FILT | UV optical filter |

## Measurement parameters

### Rev. E vendor request D4

The 14-byte payload uses big-endian fields.

| Offset | Size | Meaning |
|---:|---:|---|
| 0 | 4 | Integration clock count |
| 4 | 4 | Lamp-on sub-clock count |
| 8 | 4 | Requested measurement count |
| 12 | 2 | Measurement mode flags |

| Value | Argyll identifier | Meaning |
|---|---|---|
| 0x0000 | — | No internal illumination selected; dark or externally illuminated measurement depending on context |
| 0x0100 | I1PRO2_MMF_LAMP | Incandescent illumination |
| 0x0200 | I1PRO2_MMF_UV_LED | UV LED illumination |
| 0x0300 | I1PRO2_MMF_WL_LED | Wavelength-reference LED illumination |
| 0x0001 | I1PRO2_MMF_SCAN | Scan instead of spot |
| 0x0004 | I1PRO2_MMF_RULER_START | Start ruler tracking |
| 0x0008 | I1PRO2_MMF_RULER_END | End ruler tracking |

### Rev. A–D vendor requests C1 and C2

| Mask | Argyll identifier | Meaning |
|---|---|---|
| 0x01 | I1PRO_MMF_SCAN | Scan vs spot |
| 0x02 | I1PRO_MMF_NOLAMP | Internal illumination disabled |
| 0x04 | I1PRO_MMF_LOWGAIN | Normal gain vs high gain |

## Vendor control requests

| bRequest | Direction | Data size (bytes) | Purpose |
|---|---|---:|---|
| C0 | OUT | 0 | Legacy measurement trigger |
| C1 | OUT | 8 | Set legacy measurement parameters |
| C2 | IN | 8 | Get legacy measurement parameters |
| C3 | OUT | 6 Rev. E / 8 legacy | Initiate EEPROM write; bulk OUT 03 |
| C4 | OUT | 6 Rev. E / 8 legacy | Request EEPROM read; bulk IN 82 |
| C9 | IN | 8 | Instrument status / miscellaneous parameters |
| CA | OUT | 2 Rev. E / 1 legacy | Instrument reset/power-mode mask |
| CF | OUT | 1 | Set measurement clock mode |
| D0 | OUT | 8 | Terminate switch handling |
| D1 | IN | 6 | Read measurement clock mode and clock parameters |
| D2 | IN | 8 | Read chip ID |
| D4 | OUT | 14 | Rev. E measurement trigger |
| D5 | IN | 16 | Rev. E measurement characteristics |
| D6 | OUT | 4 | Indicator sequence length; subsequent bulk OUT 03 |
| D7 | OUT | 2 | Tentatively stop ruler tracking; exact parameter semantics unknown |
| D8 | IN | 4 | UV voltage before/after measurement |
| D9 | IN | 4 | EEPROM size |

### D6 indicator LED channel mask

| Mask | Channel |
|---|---|
| 0x01 | Right red |
| 0x02 | Right green |
| 0x04 | Right blue |
| 0x08 | Left red |
| 0x10 | Left green |
