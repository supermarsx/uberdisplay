---
id: allowed-pcs
title: Allowed PCs and the PCs screen
section: Connecting
order: 80
keywords: allowed pcs, approve, approval, block, forget, who can connect, pcs screen, hosts, access, single address, trust
platforms: android
links: android:screen/pcs = Open PCs; android:settings/connection = Open Connection settings
---
The device decides which PCs may connect before it reads anything a PC sends.

## Who can connect

Settings, Connection, **Allowed PCs**:

| Choice | Effect |
| --- | --- |
| Any PC on the network | Every PC that reaches the port may connect. This is the default. |
| Only PCs I approve | An unknown PC causes a question on the device. |
| Only one address | Only the address entered under **The only PC address allowed** may connect. While no address is set, nothing on the network can connect. |

In the USB modes the PC on the cable counts as one PC.

## The approval question

With **Only PCs I approve**, a connection from an unknown address shows "Allow this PC" on whichever screen is in front, with three answers:

- **Always allow** remembers the PC.
- **This time only** lets it connect once.
- **Deny** closes the connection.

If nobody answers within 30 seconds, the question is taken down and the PC is turned away. The host then reports that the device refused this PC.

## The PCs screen

**PCs** on Home, or Settings, Connection, **PCs**, lists every PC the device remembers. The connected PC is first. For each PC the screen shows its name, id when known, last address, route, first and last connection, access and whether it is paired.

| Action | Effect |
| --- | --- |
| Rename | A name shown on this device only. Leave it empty to remove the name. |
| Allow or block | **Allow** connects without a question. **Follow the setting** uses Allowed PCs. **Block** never connects; the connection is closed before anything is read. |
| Forget | Removes the PC with its name and its allow or block choice. It is listed again the next time it connects. |

A PC is recognised by its address, or by the cable on USB. Every PC that connects through the same route is recognised as the same PC. The name and id of a PC are known once it has been paired.

## Related

- [Pair with a QR code](topic:pairing)
- [Permissions and privacy](topic:permissions-privacy)
