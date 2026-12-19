# UberDisplay

[![Project status: in development](https://img.shields.io/badge/status-in%20development-7c3aed?style=flat-square)](spec.md)
[![Targets: Android and PC](https://img.shields.io/badge/targets-Android%20%2B%20PC-2563eb?style=flat-square)](spec.md)
[![License: MIT](https://img.shields.io/badge/license-MIT-15803d?style=flat-square)](license.md)

[![GitHub stars](https://img.shields.io/github/stars/supermarsx/uberdisplay?label=stars&style=flat-square)](https://github.com/supermarsx/uberdisplay/stargazers)
[![GitHub forks](https://img.shields.io/github/forks/supermarsx/uberdisplay?label=forks&style=flat-square)](https://github.com/supermarsx/uberdisplay/forks)
[![Open issues](https://img.shields.io/github/issues/supermarsx/uberdisplay?label=issues&style=flat-square)](https://github.com/supermarsx/uberdisplay/issues)

UberDisplay is a multi-component system that turns an Android device into an
external display and input surface for a host computer. This repository
includes the Android app (`android/`), SonarPen SDK samples
(`libs/sonarpen-sdk/`), and the authoritative product and protocol spec
(`spec.md`).

## Objectives
- Provide a low-latency Android mirror client with touch, pen, and keyboard
  input back to the host.
- Support Wi-Fi, wired Ethernet, and direct Android USB with a documented protocol.
  See [connection modes](docs/reference/connection-modes.md) for what works and what still needs testing.
- Maintain a clear separation between Android client, PC host app, and driver
  components as the project evolves.

## Supported / Target Features
Supported today (reference assets):
- Android app project under `android/`.
- SonarPen SDK and Android sample projects under `libs/sonarpen-sdk/`.
- Magisk root module skeleton under `magisk/uberdisplay-root/`.
- Protocol and product specification in `spec.md`.

Targeted by the spec:
- Android client implementation (active in `android/`).
- PC host app (Tauri + Rust backend + Next.js frontend).
- Shared Rust protocol and transport crates.
- Windows virtual display driver integration.
- Enhanced input modes, action menu, and diagnostics.

## Where to Start
- Browse the [documentation](https://supermarsx.github.io/uberdisplay/) for the quick start, compatibility, troubleshooting, and build instructions. [Source](docs/index.html).
- All documents are indexed in [docs/README.md](docs/README.md).
- Read `spec.md` for system goals, protocol details, and architecture targets.
- The Android app lives in `android/app/src/main/`.

## Quick build
From `android/`, run `./gradlew testDebugUnitTest assembleDebug` (PowerShell: `.\gradlew.bat testDebugUnitTest assembleDebug`). This produces a **debug APK**, not a release installer. See the [build guide](https://supermarsx.github.io/uberdisplay/#build) for the Windows host and prerequisites.

## Android Layout
- `android/app/src/main/java/com/supermarsx/uberdisplay/` contains app code.
- `android/app/src/main/res/` contains layouts, strings, themes, and preferences.