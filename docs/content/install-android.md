---
id: install-android
title: Install the app on the device
section: Getting started
order: 20
keywords: install, apk, build, gradle, android, sideload, debug build, update
platforms: android
---
There is no published release package at the time of writing. The app is built from the source code and installed as a debug build.

## Build the app

1. Install JDK 17 and the Android SDK with Platform 34.
2. Get the source code from the project repository.
3. In the `android` folder run `./gradlew assembleDebug`. On Windows PowerShell use `.\gradlew.bat assembleDebug`.
4. The package is written to `android/app/build/outputs/apk/debug/`.

## Install it

- With the device attached and USB debugging on, run `./gradlew installDebug` in the `android` folder.
- Or copy the APK file to the device and open it there. Android asks for permission to install from that source.

## After installing

The first start opens the setup guide. See [First run on the device](topic:first-run-android). Nothing listens for a PC until the guide has been finished or skipped.

## Updating

Install the newer package over the existing one. Settings, the macro pad and the list of PCs are kept. The version is shown at the bottom of Home and under Settings, About.

> Note: The app includes the SonarPen SDK, which has its own terms. A build made for personal use is not permission to redistribute that SDK.
