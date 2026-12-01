# Printers and transports

> **Who this is for:** anyone adding a printer, choosing between PDF and a label language, or wondering why USB works on one system and not another.
> **What you will know after reading:** the four ways to reach a printer, how the app finds printers on the network, the two output paths (document vs bitmap), the five label dialects, and what changes per operating system.

A printer is configured with a **type** (how to reach it) and a
**language** (what it understands).

## Transports: how to reach a printer

- **Network printers** are reached over the office protocol IPP
  (Print-Job requests, default port 631) or over a raw TCP socket (default
  port 9100 — bytes in, paper out). Before sending, the app can probe the
  printer in its own dialect to catch an offline or faulted machine early.
- **System printers** go through the operating system: the Windows spooler on
  Windows, CUPS on Linux. The app hands over finished bytes and lets the OS
  queue them.
- **USB printers** are reached through the OS. On Windows that is the
  spooler: the printer must already be installed as a Windows printer, and
  the app does not open the USB device itself. On Android USB is driven
  directly (bulk-OUT through `UsbManager`). On Linux there is no direct
  transport; the app reports USB as unsupported and tells the operator to
  install the device as a CUPS raw queue instead (e.g.
  `sudo lpadmin -p Label -m raw -v usb://... -E` and add the queue as type
  `system`). A raw queue passes `application/octet-stream` bytes unchanged,
  so ESC/POS, ZPL, TSPL, CPCL and raster reach the head exactly as encoded.
- **Bluetooth printers are driven directly, with no driver**, on every
  platform that has them: Android dials an RFCOMM socket through the Kotlin
  plugin, Linux dials one straight from the kernel's Bluetooth stack, and
  Windows writes to the paired device's own COM port (found from the row's
  MAC, or named outright as `COM7`). Pairing itself stays an OS flow — the
  printer is paired in the system's Bluetooth settings first — and only
  classic serial (SPP) printers are supported, not BLE.

  Each Bluetooth row also carries a manual **"Print through the OS
  driver"** option (`via_driver`, off by default) that picks the *other*
  path and only that path: on Windows the job goes to the printer queue
  installed under the same name, on Linux to this printer's CUPS queue
  (created with `lpadmin` under the same name) — the driver in between
  rasterizes, so PDF works there. The app never switches paths on its
  own: a driverless row that names no COM port on Windows fails with
  guidance instead of quietly using the queue, a driver row never dials
  the device, and Android has no driver path yet — the option is hidden
  in its UI and a row carrying it is refused with a clear message.

  A driverless send is **paced**: the job is written in small chunks
  (default 512 bytes) with a short pause between them (default 50 ms),
  and the connection is flushed and given a moment to settle before it
  closes. A head that is slower than the RFCOMM pipe drops the bytes a
  one-shot write overruns — the classic "the app said success but only a
  couple of characters came out" failure — so the pacing keeps the pipe
  ahead of the head instead. The total pause time is budget-capped so
  even a 1 MiB raster job stays under the 30 s Bluetooth timeout, and a
  failed chunk names how many bytes made it. The chunk size (32–8192
  bytes) and pause (0–2000 ms) are per-printer advanced settings —
  `BluetoothDelivery`, stored under the `bluetooth` key of the row's
  `default_settings_json` — settable from the printer form's Advanced
  section, where blank means the built-in default.

## Discovery

Discovery lists the machine's OS queues (Windows spooler, CUPS) and, on
Android, USB devices. On top of that, a bounded mDNS browse finds network
printers on the LAN — the IPP services `_ipp._tcp` and `_ipps._tcp`
(become type `ipp`) and the raw-TCP services `_pdl-datastream._tcp` and
`_printer._tcp` (become type `raw_tcp`) — so a printer that advertises itself
appears in the list with its address, and a tap adds it without typing
anything. Hosts that do not resolve to a private address are skipped, and the
browse is one-shot (a few seconds per tap, plus a short automatic window
after the page opens), never a continuous scan.

A **test print** runs the entire pipeline end to end with mock data to prove
a new printer works. The connectivity check that precedes it never puts
anything on paper: Windows system and USB queues report their status,
Bluetooth checks the COM port's status (or its OS queue's status when the
row prints through the driver), and network printers only connect. A
driverless RFCOMM row skips the separate check — its socket is stateful and
a probe right before the real send can make some heads drop the job, so the
send itself reports a dead address. What the test puts on paper depends on
the language: a command-language printer (ESC/POS, TSPL, ZPL, CPCL) gets one
plain line of text in its own language — if it reads, the wire works — and
everything else gets a bordered test page, so a blank sheet is obvious.

## Languages: two fundamentally different paths

The printer's language decides what the backend produces.

**The PDF path** is for office printers: the page is rendered at its real
size in millimetres and the resulting document is sent untouched. No
screenshot, no translation — the printer's own PDF interpreter does the work.
A job may also carry an *existing* PDF document (the `pdf` field of
`POST /v1/print`) instead of a template: on a PDF-language printer it is
sent untouched like any rendered one. A command-language head cannot
consume a PDF — the app no longer ships a PDF rasteriser — so such a job
is refused at the render stage, pointing at label templates instead. See
[rendering and layout](./RENDERING_AND_LAYOUT.md) for the details.

**The bitmap path** is for receipt and label printers, which understand small
command languages rather than documents. The sheet is photographed at exactly
the printer's dot density — one screen pixel per printer dot, so nothing is
resampled or blurred. Sheets are laid out in millimetres, so before the
photograph the whole sheet is scaled so the paper's width spans exactly the
printer's dot width: one millimetre of design becomes one millimetre of label
at that printer's resolution, rather than a small sheet floating in a large
capture area. The result is reduced to pure black and white and packed into
bits.

Those bits are then wrapped in the printer's dialect:

- **Receipt printers (ESC/POS)** get an initialize command followed by a
  raster-graphics command carrying the raw bitmap.
- **TSPL label printers** get a short script: label size, gap size,
  direction and origin, a clear command, the bitmap, and a print command.
- **Zebra printers (ZPL)** get a format frame with the bitmap encoded as
  hexadecimal text (readable, but roughly twice the size of raw bytes).
- **Mobile CPCL printers** get a compact header, one hex line per row, and a
  print command.
- **Bare-bitmap devices** (some spoolers and bridges) receive just the packed
  dots with no command language at all.

Two details matter in practice. First, the label dimensions in those headers
describe the paper, not the design: the size headers and the rendered dots
both use the paper dimensions, so the bytes and the sheet always agree — a
wrong paper choice in the Print page mis-sizes the label even when the
preview (which shows the same mapping) warned you. Second, copies are a send
loop, not a language feature: the finished payload is transmitted once per
copy, except on transports (IPP/CUPS) that take a hardware copies count.

## Per operating system

The pipeline is identical on every OS; what changes is how pages become bytes
and which transports exist.

- **Windows** renders PDFs through the built-in browser engine (kept warm in
  the background for speed) and reaches printers via network protocols or the
  system spooler. USB printers go through the spooler too, so they must be
  installed as Windows printers first. Bluetooth is driverless by default:
  the job is written straight to the paired device's COM port. A row with
  **"Print through the OS driver"** on flips that manually — jobs go to
  the printer queue of the same name (datatype-aware, so PDF is
  printable), and nothing chooses between the two paths automatically.
- **Linux** renders through headless Chromium, which must be installed
  (the `.deb` declares `cups` and a Chromium-family browser; the AppImage does
  not bundle one and warns once at startup if none is found —
  `apt install chromium` or `google-chrome`) and reaches printers via network
  protocols or CUPS (including CUPS raw queues that front USB
  thermal heads — `lpadmin -m raw`, declared as `system` with
  `application/octet-stream`). The browser stays running in the background so
  every print only opens a tab, like on Windows. Direct USB is not
  supported — the app tells the operator to use the CUPS raw route instead.
  Bluetooth is direct by default: an RFCOMM socket to the device paired
  in the OS's Bluetooth settings, dialled from the row's MAC (channel 1
  unless the address ends in `:2`–`:30`). A row with **"Print through
  the OS driver"** on prints through its CUPS queue instead — addressed
  by the row's name, never by the MAC — and the two paths never switch
  on their own.
- **Android** renders PDFs through the system WebView, and renders
  ESC/POS, ZPL and TSPL jobs directly: the same WebView measures the page
  at the head's own resolution (1 CSS px = 1 dot, via a density-160
  context) and the device thresholds the pixels to 1-bit dots before the
  encoder. Those languages are not yet verified on a real head (PLAN §4,
  D4.1), so the printer form offers only the QA'd ones and labels them
  accordingly; CPCL and raster encode on the device as well and are held
  back by the same gate — only PDF still needs a paired PC, unless the
  phone setting `render_docs_on_phone` ("Render documents on this phone",
  Settings → Devices) is on: then the same WebView lays the sheets out at
  CSS-pixel size (a density-160 context, 96 px per inch) and draws them onto
  a `PdfDocument` (`htmlToPdf` → `PdfRenderer::android_webview_pdf`), and no
  peer is probed. Unlike the thermal raster path, that WebView runs scripts:
  the layout's pagination script adds a sheet per page of content past the
  first, and Kotlin waits (bounded, 5 s) for the frame count to settle
  before drawing. The thermal raster WebView runs scripts too, so it can
  capture every paginated sheet. A PDF
*input* job (an existing document instead of a template) is for
PDF-language printers: a thermal head cannot consume a PDF, so the job
is refused. Network
  printers are added by address or picked from an mDNS scan of the LAN;
  USB printers are listed through the USB host API, and Bluetooth
  printers are chosen from the bonded devices, which the Add sheet lists
  by name and MAC address. A background
  service, on by default, keeps the print queue draining even after the app
  is swiped away (Open and Close sit on its notification), and the app can
  request exemption from battery optimization so the system doesn't defer
  prints.
- **macOS** is not a print target: rendering and delivery both report
  unsupported rather than failing mysteriously.

See also: [rendering and layout](./RENDERING_AND_LAYOUT.md) (how the pages
get here), [queue and history](./QUEUE_AND_HISTORY.md) (how the job is
tracked), and the [glossary](../GLOSSARY.md).
