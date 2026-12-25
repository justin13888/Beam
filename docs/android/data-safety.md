# Android data-safety answers

The answers to Play Console's **App content → Data safety** form for the Beam Android app
(`dev.beam.android`), with the evidence for each. Enter them as written; change this file first
when the app changes, and Play Console after it is merged.

`PlayListingTest` (`beam-android/app/src/test/kotlin/dev/beam/android/PlayListingTest.kt`) holds
the [Permissions](#permissions) table to the release build's merged manifest -- the manifest Play
reads, which includes every permission a library adds. A permission added anywhere, or one
removed, fails `android:test` until this file answers for it.

The public privacy policy is the `/privacy` page of the docs site
(`beam-docs/src/pages/privacy/index.astro`); its URL goes in **App content → Privacy policy**.

The answer to **App content → Sign in details** is in [demo-mode.md](demo-mode.md). The demo it
describes sends nothing anywhere, so it changes no answer here.

## Form answers

| Question | Answer |
|---|---|
| Does your app collect or share any of the required user data types? | **No** |
| Is all of the user data collected by your app encrypted in transit? | Not asked once the answer above is No |
| Do you provide a way for users to request that their data is deleted? | Not asked once the answer above is No |

The store listing then reads "No data collected" and "No data shared with third parties".

### Why the answer is No

Play counts data as collected when it is transmitted off the device, and as shared when it is
transferred to a third party. What the app transmits, and where:

* **To the Beam servers the user adds, and to nothing else the project runs.** The app calls only
  the server addresses the user enters: the API, streams, subtitles and artwork (served by the
  server itself, ADR-0015), watch progress and history, downloads, and playback telemetry events
  -- counts of starts, stalls and failures that the server keeps for its own administrators
  ([ADR-0019](../architecture/decisions/ADR-0019-telemetry-posture.md), *Playback telemetry*).
  The project operates no server and receives none of this. The server belongs to the user, or
  to someone the user chose to sign in to, so the transfer is to a destination the user picks and
  not to the developer.
* **To that server's identity provider, at the user's request.** Signing in opens the identity
  provider the server names, in the sign-in view or the browser, or shows a device code to approve
  there. What the user types goes to that provider, never through the app's own code.
* **Nothing else.** The app contains no analytics, advertising, attribution or crash-reporting SDK
  and has no update check (ADR-0019). Crash reports reach the developer only through Play's own
  Android vitals, which Google discloses itself and an app does not declare.

On the device, the server list, session secret, trusted certificate fingerprints, downloads and
their artwork are excluded from cloud backup and device transfer (`BackupRulesTest`), so a backup
does not carry them off the device either.

**If Play review reads a user-chosen server as collection**, the fallback is to declare, for each
type below: *collected*, *not shared*, *processed ephemerally: no*, *required*, purpose *App
functionality*, *encrypted in transit: yes* (the manifest does not opt into cleartext traffic, so
the platform refuses plain HTTP), and *deletion: users can ask the server's operator* -- the
project cannot delete data it never holds.

| Play data type | What it is in Beam |
|---|---|
| Personal info → User IDs | The account the user signs in to the server with |
| App activity → In-app search history | Explore's search text, sent to the server to filter titles |
| App activity → Other actions | Watch progress and history |
| App info and performance → Diagnostics | Playback telemetry events |

## Permissions

Every permission the release build requests, from the merged manifest. "Declared by" names the
manifest that adds it.

| Permission | Declared by | Why | Data it reaches |
|---|---|---|---|
| `android.permission.INTERNET` | `app` | Reach the user's Beam servers and their identity provider | None on the device; carries the traffic described above |
| `android.permission.ACCESS_NETWORK_STATE` | `app` | Send queued watch progress once the device is back online | Whether a network is available |
| `android.permission.ACCESS_LOCAL_NETWORK` | `app` | Reach a Beam server on the local network, which Android 17 (API 37) allows only with this runtime permission; asked for before the first connection, and a refusal still reaches a server on a public address | None on the device; carries the traffic described above |
| `android.permission.FOREGROUND_SERVICE` | `core/media` | Keep playback and downloads running while the app is in the background | None |
| `android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK` | `core/media` | The foreground service type the playback service declares (API 34+) | None |
| `android.permission.FOREGROUND_SERVICE_DATA_SYNC` | `core/media` | The foreground service type the download service declares (API 34+) | None |
| `android.permission.POST_NOTIFICATIONS` | `core/media` | Show the playback controls and download progress notifications (API 33+) | None |
| `android.permission.WAKE_LOCK` | `core/media` | Keep the CPU awake for playback and for a running download | None |
| `android.permission.RECEIVE_BOOT_COMPLETED` | `core/media` | Let the platform reschedule an unfinished download after a restart | None |
| `dev.beam.android.DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION` | `androidx.core` | A signature permission androidx.core defines so the app's own runtime broadcast receivers stay private to it | None |

The app requests no location, contacts, camera, microphone, storage, phone, calendar, SMS or
advertising-ID permission, and so Play's sensitive-permission declarations do not apply.
