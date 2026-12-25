# Google Play listing for the Android app

Store-listing material for `io.ghostex`, the Play build of the phone app (`GHOSTEX_ANDROID_DISTRIBUTION=play`, `GHOSTEX_ANDROID_SELF_UPDATE=0`). These files are what a person pastes into Play Console. Nothing here is read by `tooling/release-mobile/play-upload.mjs` or the release workflows.

The listing text and graphics were checked against **14.1.0**, and the release notes are for the same version. Only claims the released Android app keeps belong here. Play does not read this folder: after a change, someone has to paste it into Play Console.

| File | What it holds |
| --- | --- |
| `listing.json` | Name, short description, URLs, category, and where the other files live |
| `description.en-US.txt` | Full description, en-US |
| `release-notes.en-US.txt` | What's new for 14.1.0. Play allows 500 characters. Paste it, or pass it as `GHOSTEX_PLAY_RELEASE_NOTES` |
| `PLAY-CONSOLE.md` | Checklist for the rest of the store setup: permissions, Data safety, content rating, audience |
| `graphics/icon-512.png` | Hi-res icon, 512×512, 32-bit PNG |
| `graphics/feature-graphic.png` | Feature graphic, 1024×500, 24-bit PNG, no alpha |
| `graphics/phone/01`–`08` | Phone screenshots, 1080×1920, 24-bit PNG, no alpha, in file-name order |
| `graphics/captions.json` | The caption and the alt text of each picture |
| `graphics/source/phone/` | The untouched screenshots the pictures are made from |
| `graphics/compose.py` | Regenerates the graphics and checks the text lengths and image sizes |

`python3 tooling/release-mobile/play-store/graphics/compose.py` rewrites the graphics. `python3 tooling/release-mobile/play-store/graphics/compose.py --check` only checks them. It needs Pillow (`pip install pillow`).

## Screenshots

`graphics/source/phone/` holds untouched 1080×1920 screenshots of the Android app itself: the 14.1.0 app (its x86_64 build) on a headless virtual phone with Android 15, connected to a throwaway test server (`cargo xtask test-server`). The projects, chats, code and web page in them are made up, and a stand-in script plays the agent. `compose.py` puts the caption from `graphics/captions.json` above each one and never changes the app's own pixels. `compose.py --plain` leaves the captions out.

What to keep when the pictures are taken again:

- Never show a real project, name, path or computer. The Web Preview start page lists what really runs on the computer, so open the page first and take the picture after.
- No phone frame, no price or award words, and captions on at most a fifth of the picture ([Google's picture rules](https://support.google.com/googleplay/android-developer/answer/9866151)).
- Play takes 2 to 8 phone pictures. `captions.json` also has the alt text for each, 140 characters at most.
- The feature graphic has no app icon in it, because Play already shows the icon beside it.

Tablet screenshots are not included.

## Text lengths

Play's limits, and the counts for the text in this folder (a trailing newline is not counted):

| Field | Characters | Limit |
| --- | ---: | ---: |
| App name | 25 | 30 |
| Short description | 69 | 80 |
| Full description | 2327 | 4000 |
| Release notes (14.1.0) | 416 | 500 |

The name matches the App Store name, `Ghostex: AI Coding Agents`.
