# Play Console checklist for Ghostex (`io.ghostex`)

Fill these in Play Console for the Android app. The listing text and graphics are the other files in this folder. This checklist is the rest: permissions, Data safety, content rating, and audience.

The binary is the Play App Bundle from `tooling/release-mobile/android.sh` with `GHOSTEX_ANDROID_DISTRIBUTION=play` (which sets `GHOSTEX_ANDROID_SELF_UPDATE=0`). For 11.0.0 that script's version code is **110000** (`MAJOR * 10000 + MINOR * 100 + PATCH`). Play updates of the installed app replace the binary. The Play build does not declare `REQUEST_INSTALL_PACKAGES` and has no in-app APK installer. Release builds still check `https://ota.ghostex.dev` for a JavaScript update of the same runtime version (`app.config.js`, `src/updates/overTheAir.ts` in the phone app).

Store listing to paste from this folder:

- App name: `Ghostex: AI Coding Agents`
- Short description: the `shortDescription` in `listing.json`
- Full description: `description.en-US.txt`
- Release notes: `release-notes.en-US.txt`
- Icon, feature graphic, and the seven phone screenshots in `graphics/`
- Privacy policy: `https://ghostex.dev/privacy-policy`
- Website: `https://ghostex.dev`
- Email and phone: the support contact already used for the App Store

App access: the app shows an empty setup screen until it is paired with a computer running Ghostex. Give the reviewer a computer that stays online, the same way the App Store review notes do (`tooling/release-mobile/app-store/README.md`), and tell them to use **Use Tailscale → Or type the details** with the SSH address, username, and password. Easy Connect codes expire.

Pricing: Free. Countries: the same set as the rest of Ghostex, including whatever you decided about France and encryption for the iOS app. The phone uses its own SSH and WireGuard, not only the platform's TLS.

Ads: No. In-app products: none. The app does not use the advertising ID.

Category: **Productivity**. Play has no Developer tools category. Productivity matches the App Store secondary category (`PRODUCTIVITY`); Tools is the other reasonable choice.

## Permissions

This list is **derived**, not read from a built Play AAB. This environment has no Android SDK, release keystore, or staged native libraries, so `expo prebuild` and `bundleRelease` were not run. The list is the union of:

- `modules/ghostex-native/android/src/main/AndroidManifest.xml` in the phone app (pinned submodule `apps/mobile/app`)
- the Expo config plugins in `app.json` / `app.config.js` with `GHOSTEX_ANDROID_SELF_UPDATE=0`
- the Android manifests of the Expo libraries the app depends on (camera, image picker, file system, notifications, updates, haptics, speech recognition) and of `firebase-messaging` 25.0.1, which `expo-notifications` links

After the first Play AAB exists, confirm with `aapt dump permissions` on the universal APK that `android.sh` already builds for its own checks, and correct this list if a transitive manifest adds a row. In particular, look for `com.google.android.gms.permission.AD_ID`. It was not in the manifests inspected. If a Play services library merges it, remove it (`blockedPermissions`) and answer Play's advertising-ID question **No**. The app does not read the advertising ID.

### Removed on the Play build

`app.config.js` writes these with `tools:node="remove"` so a library cannot merge them back in:

| Permission | Why it is absent |
| --- | --- |
| `android.permission.REQUEST_INSTALL_PACKAGES` | The GitHub APK's self-updater. Play rejects it. Off when `GHOSTEX_ANDROID_SELF_UPDATE=0`. |
| `android.permission.SYSTEM_ALERT_WINDOW` | Expo template leftover. `blockedPermissions` in `app.json`. The app does not draw over other apps. |

### Expected uses-permission rows

| Permission | Where it comes from | Why it is there |
| --- | --- | --- |
| `android.permission.INTERNET` | ghostex-native, expo-file-system, React Native | SSH to the paired computer, Easy Connect, the update check, and Send Bug / Feedback. |
| `android.permission.ACCESS_NETWORK_STATE` | ghostex-native, expo-updates, firebase-messaging | Know whether a connection is available. |
| `android.permission.ACCESS_WIFI_STATE` | ghostex-native | The notification's Keep-awake action holds a high-performance wifi lock next to a partial wake lock, so an open terminal stays connected. |
| `android.permission.WAKE_LOCK` | ghostex-native, firebase-messaging | Same Keep-awake action (`PARTIAL_WAKE_LOCK`). Firebase messaging declares it too. |
| `android.permission.FOREGROUND_SERVICE` | ghostex-native | Required to run `GhostexForegroundService`. |
| `android.permission.FOREGROUND_SERVICE_SPECIAL_USE` | ghostex-native | The session-list notification. Declaration text below. |
| `android.permission.FOREGROUND_SERVICE_MICROPHONE` | ghostex-native | Voice agent with the screen locked. Declaration text below. |
| `android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK` | ghostex-native | Read aloud with the screen locked. Declaration text below. |
| `android.permission.RECORD_AUDIO` | ghostex-native, and the expo-speech-recognition plugin | Dictate and the voice agent. Runtime prompt when the user starts one. |
| `android.permission.MODIFY_AUDIO_SETTINGS` | ghostex-native | Route audio during a voice conversation. |
| `android.permission.CAMERA` | expo-camera plugin and library, expo-image-picker | Scan a pairing code, and take a photo to attach to a session. Runtime prompt. |
| `android.permission.POST_NOTIFICATIONS` | ghostex-native, expo-notifications, firebase-messaging | The ongoing session notification and the agent alerts (Android 13+). The app asks for it once a computer is saved, after its own question. |
| `android.permission.VIBRATE` | expo-haptics | Key and control haptics. |
| `android.permission.DETECT_SCREEN_RECORDING` | ghostex-native (from 14.1.0) | Android 15 and newer tells the app that a screen recording started, so Broadcast mode can hide keys, passwords and names. Granted at install, no prompt. The app learns only that a recording is on; it never sees or records the screen. |
| `android.permission.RECEIVE_BOOT_COMPLETED` | expo-notifications | Merged from that library. The Android session notification is started by the app while it runs, not by a boot receiver the app schedules. |
| `com.google.android.c2dm.permission.RECEIVE` | firebase-messaging | Agent alerts (an agent finished, needs you or failed) that the user's own computer sends through the Expo Push Service and Firebase Cloud Messaging, once the user turned Notifications on (`src/notifications/notificationCentre.ts`, `pushToken.ts`). Android's ongoing notification is the foreground service, not FCM. |
| `android.permission.READ_EXTERNAL_STORAGE` (`maxSdkVersion` 32) | expo-file-system, expo-image-picker | Legacy storage for Android 12 and below. Not requested on Android 13+. |
| `android.permission.WRITE_EXTERNAL_STORAGE` (`maxSdkVersion` 32) | expo-file-system, expo-image-picker | Same. |

Not declared, on purpose: `READ_MEDIA_IMAGES`, `READ_MEDIA_VIDEO`, `READ_MEDIA_AUDIO`, `ACCESS_FINE_LOCATION`, `ACCESS_COARSE_LOCATION`, `READ_CONTACTS`, and any billing permission. Photos are taken with the camera or picked with the system picker (`expo-image-picker`'s library launcher, `expo-document-picker` for files). Do not add a broad photo-library permission to satisfy a form.

The app reads pairing codes on the phone with its own scanner. ML Kit's barcode scanner is gone since 12.11.0, but a small part of ML Kit is still in the app and starts with it.

Package visibility (`<queries>`, not permissions): the Tailscale app, a text-to-speech engine, an http viewer for "Open in browser", and a speech-recognition service. The speech plugin names `com.google.android.googlequicksearchbox` so Android 11+ can see a recognition service. Dictate uses a recognizer only for "Dictate on this phone" and, from 14.1.0, for the words shown while the computer writes the text; see Data safety.

### Foreground service declaration

One service, `expo.modules.ghostexnative.GhostexForegroundService`, `android:foregroundServiceType="specialUse|microphone|mediaPlayback"`. Play's special-use subtype must be the manifest property verbatim:

> Shows a live list of the user's coding agent sessions on their own computers, with each session's status, and keeps the SSH connections that feed it open while the app is in the background. Tapping a session opens it; Exit in the notification stops the service.

Paste that as the special-use description. It is `android.app.PROPERTY_SPECIAL_USE_FGS_SUBTYPE` in the native manifest. A video of the notification (session rows, tap opens the session, Exit stops it) is what Play's special-use review usually asks for.

Why each type:

- **specialUse.** While at least one computer is saved, the service posts a silent ongoing notification listing that computer's agent sessions and their status, and keeps the SSH connections (and warm terminals) that feed the list open in the background. The user turns it off with Exit. This is not a short data sync and not location. `src/app/persistentNotification.ts` starts it only on Android.
- **microphone.** A voice-agent conversation adds the microphone type to the same service, only after the user starts it from the foreground and only if `RECORD_AUDIO` is granted. The notification becomes "Voice mode on" with Hang up and Mute, so the conversation continues with the screen locked. It is not a second service.
- **mediaPlayback.** Read aloud (auto-read) adds the media-playback type while the app is in front. The notification reads "Reading <session> aloud" with Pause, Resume, and Stop, and speech continues with the screen locked. Stop ends playback and turns auto-read off. A call and read-aloud share the one notification.

### Microphone and camera

**RECORD_AUDIO.** The user starts Dictate in the chat or a voice-agent conversation. The phone records the microphone to a file, then sends that file to Ghostex on the user's own computer. The computer transcribes it, or runs the voice agent, with the speech service configured there (xAI, OpenAI, or local Hex). The recording is not sent to Ghostex's servers. The runtime prompt is the one in `app.json` (`expo-speech-recognition`'s `microphonePermission`). That sentence also says the microphone is used to record a video attachment. The composer picker that ships asks for images, not a video recording (`src/chat/native/composer/attachments.ts`). Declare the microphone for Dictate and the voice agent, which are the paths the code runs.

**CAMERA.** Two uses, both from the user: scan the pairing code on the computer (Scan code, read on the phone), and take a photo to attach to a session. The prompt text is `expo-camera`'s `cameraPermission` in `app.json`.

## Data safety

These are the answers in the Console, submitted on 28 December 2026 and accepted by Google on 29 December ([public page](https://play.google.com/store/apps/datasafety?id=io.ghostex)). They match the 14.3.0 app and section 9 of [the privacy policy](https://ghostex.dev/privacy-policy). A change to what the phone sends needs a new answer here, in the Console and in the policy before it reaches phones, over the air too. "Collected" is Play's word: data leaves the phone. "Required" means the user can't choose.

**Does the app collect or share any of the required user data types?** Yes.

**Is all of the user data collected by the app encrypted in transit?** Yes. The phone talks to the computer over SSH, and over WireGuard when Easy Connect cannot go direct (the relay cannot read the tunnel). Update checks and feedback use HTTPS.

**Do you provide a way for users to request that their data is deleted?** Yes. A feedback issue is public on GitHub; the privacy policy says to ask Ghostex support to have one removed. Usage analytics are sent by Ghostex on the computer, under that computer's usage-analytics setting, not by a phone account (there is none). The update check's installation identifier is not stored (privacy policy).

**Independent security review?** No, unless you have commissioned one.

**Account creation?** No. The app has no Ghostex account.

The phone does not sell data. It does not collect precise location, contacts, SMS, financial info, or health info. Chats and project files that travel only between the phone and the user's own computer are end-to-end encrypted and need no answer. Cloud Boxes started from the phone are the exception: see the rows below.

| Data type | Collected | Shared | Purpose | Why |
| --- | --- | --- | --- | --- |
| Device or other IDs | Yes, required, not ephemeral | Yes | App functionality, Analytics | Every update check sends a random installation ID to `ota.ghostex.dev`, which doesn't store it. With Notifications on, the push token goes to Expo and Google (Firebase Cloud Messaging) and to the user's own computers (`src/notifications/pushToken.ts`). Shared for Analytics because of ML Kit's installation ID. |
| Diagnostics | Yes, required | Yes, Analytics | Analytics, App functionality | Phone OS, app version and the reason of a failed connection go through the computer to PostHog. A report the user sends has the app version, OS and logs. What is left of ML Kit can send Google technical diagnostics; a short test of 14.3.0 on an emulator saw none, which is not proof. |
| App interactions | Yes, required | No | Analytics | The phone never calls PostHog. The computer sends the usage, under its own analytics setting (`src/analytics/clientHello.ts`, `ANALYTICS.md`). PostHog is a service provider in Google's words, so this is not sharing. |
| Messages, Other in-app messages | Yes, optional, not ephemeral | No | App functionality | A cloud chat started from the phone sends its first message and title to the cloud provider the user connected. |
| Personal info, User IDs | Yes, optional, not ephemeral | No | App functionality | The GitHub username in a bug report, and the account and user IDs inside a Codex login sent to a Cloud Box. |
| Personal info, Email address | Yes, optional, not ephemeral | No | App functionality | Cloud Boxes only: a login goes with its name in Ghostex, which is the email address unless the user named it. |
| App activity, Other user-generated content | Yes, optional, not ephemeral | No | App functionality | The text of a bug report, and a Cloud Box's repository address and branch, or the project's folder path when it has no repository. |
| Audio, Voice or sound recordings | Yes, optional | Yes | App functionality | Dictation, the voice agent and Remote screen's microphone go to the user's computer, which can use the speech service set up there. "Dictate on this phone" (off by default) uses the phone's own recognizer, which can be an online service such as Google's (`src/voice/phoneDictation.ts`). |
| Photos | Yes, optional | No | App functionality | Camera and the system photo picker, attached to a session. |
| Files and docs | Yes, optional | No | App functionality | Files the user attaches, and secret files ticked for a Cloud Box. |
| Crash logs | Yes, optional | No | App functionality | `src/feedback/`: scrubbed of tokens, keys, passwords, cookies and email addresses, reviewed by the user, then posted through `https://feedback.ghostex.dev` to a public GitHub issue. |

The form has no row for a cloud provider's key, a Claude login token or secret values. The privacy policy names them.

An alert carries the agent's or session's name, the project's name (unless hidden), the kind of event and, when an agent waits on a window, that window's app name (left out in Broadcast mode), never prompt or reply text.

Feedback is optional and user-reviewed. The App Store privacy notes treat that form as optional to disclose. Play's form is stricter about anything that leaves the device, so the row above includes it. If you omit it, the public GitHub issue is still described in the privacy policy.

**Data the form should not claim:** location, web browsing history (Web Preview loads pages from the user's computer or from a site the user typed; Ghostex does not receive that history), installed apps, contacts, calendar, or advertising ID.

## Content rating (IARC)

Recommended answers. The app's own UI has none of the restricted categories. Two answers are not "none", and they are why the target age below is 18+.

| Question | Answer |
| --- | --- |
| Violence (cartoon, fantasy, realistic, prolonged) | No |
| Sexual content or nudity | No |
| Language, profanity, crude humor | No in the app's own UI. Agent output and pages opened in Web Preview are the user's own content |
| Alcohol, tobacco, drugs | No |
| Gambling, real or simulated | No |
| Horror or fear | No |
| Contests, loot boxes, paid random items | No |
| Users can purchase digital goods | No |
| Shares the user's physical location with other users | No |
| Unrestricted internet | **Yes.** Web Preview opens an address the user types, including ordinary websites, and dev servers forwarded from their computer |
| Users can interact or exchange content with other users | **Yes, in a limited way.** Ghostex Collab lets the owner share one chat through a link and a six-digit code. A guest follows that chat in a browser. The owner chooses whether a guest's message is held, sent, or not accepted. There is no public directory, no follower graph, and no account |
| Users can share content publicly inside the app | No, apart from Send Bug / Feedback, which posts the report the user reviewed to a public GitHub issue |
| Made for children, or appealing primarily to children | No |

The computed IARC rating may land on Teen or 16+ because of unrestricted web and the share link. That is fine. Still set the target audience as below so the app is not treated as a children's app.

## Target audience

**18 and older only.** Do not select any under-18 band. The app is not designed for children and should not be in the Families program. Web Preview can open any site, and the terminal and chat show whatever the user's agents print.

## Category

**Productivity.**

Play's category list has Productivity and Tools. It does not have Developer tools. The App Store listing uses Developer tools as the primary category and Productivity as the secondary (`tooling/release-mobile/app-store/app-store.json`). Use Productivity here. Tools is the alternative if you would rather sit beside utilities.

Tags, if Play asks for them: developer tools, terminal, remote access. Do not add a game tag.
