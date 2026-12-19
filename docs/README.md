# Documentation

Everything written about the project, in one place.

## For people using the apps
- [Help topics](content/) — the source of the built-in Help in both apps (one Markdown file per topic). Run `npm run help` in `pc/` after editing.
- [Website](index.html) — the public page.

## Specification and reference
- [Product and protocol specification](../spec.md) — the authoritative description of behaviour and of every packet. Kept in the repository root.
- [Connection modes](reference/connection-modes.md) — what works over network and USB, and what still needs testing.
- [USB acceptance checklist](reference/usb-acceptance.md)
- [Stream colour contract](reference/stream-color-contract.md)
- [scRGB and P010 reference](reference/scrgb-p010-reference.md)
- [Windows display driver contract](reference/windows-display-driver-contract.md)

## Components
- [USB accessory library](../pc/usb-accessory/README.md) and its [protocol](../pc/usb-accessory/PROTOCOL.md)
- [QUIC link library](../pc/ud-link/README.md) and its [protocol](../pc/ud-link/PROTOCOL.md)
- [Windows USB filter driver](../pc/windows-usb-driver/README.md) and its [control codes](../pc/windows-usb-driver/IOCTL.md)
- [Windows virtual display driver](../pc/windows-vdd/README.md)
- [Root module](../magisk/uberdisplay-root/README.md) and its [interface](../magisk/uberdisplay-root/IPC.md)
- [Apple viewer prototype](../ios/README.md)

## Project
- [Contributor guidelines](../agents.md)
- [Open work](todo.md)
- [Third-party licences for the host](../pc/THIRD_PARTY.md), [painting credits](art/CREDITS.md), [font credits](fonts/CREDITS.md)
- [Licence](../license.md)
