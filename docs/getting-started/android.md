# Android

A universal APK (arm64-v8a and x86_64, Android 8.0+) is attached to every release. Library scanning reads the shared `Music` folder (the app asks for the audio permission on first launch); Subsonic/OpenSubsonic servers work as on the desktop. Folders and files are chosen with Android's own file dialogs: a folder you pick as a music folder (or as the converter's output folder) must be on the device's storage, a file that has no path of its own is copied to the app's cache first, and the converter writes into a folder it cannot reach by path through the access you granted when picking it. A playlist you export is saved where the file dialog says, with absolute track paths. Passwords are kept in unencrypted files in the app-private directory, as Android has no system keyring in Aulos.

[<img src="../../resources/badges/badge_obtainium.png" alt="Get it on Obtainium" height="48">](https://apps.obtainium.imranr.dev/redirect?r=obtainium://app/%7B%22id%22%3A%22io.github.m0rf30.aulos%22%2C%22url%22%3A%22https%3A%2F%2Fgithub.com%2FM0Rf30%2Faulos%22%2C%22author%22%3A%22M0Rf30%22%2C%22name%22%3A%22Aulos%22%7D)

Verification info:

- Package ID: `io.github.m0rf30.aulos`
- SHA-256 hash of the signing certificate:
  ```text
  8F:45:99:C9:AE:A2:26:37:47:7A:53:90:01:61:B4:1F:C6:2F:F4:1F:EC:69:69:87:B9:8A:0C:A2:1F:BD:BA:06
  ```
  (Check with `apksigner verify --print-certs aulos-<version>-android.apk`; the `.sha256` file next to the APK covers the file itself.)

Back to the [documentation index](../README.md).
