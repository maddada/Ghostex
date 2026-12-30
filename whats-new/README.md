# What's New

The What's New window shows a release's own pictures and words from `whats-new/<version>/`.
Each build carries the words of the newest four releases and their parts of `CHANGELOG.md`; the
pictures are fetched from the release's tag on GitHub when the window opens, so they don't make the
download bigger. A release with only fixes needs no folder: the window then shows its changelog.

A new version gets its folder before its tag:

```text
whats-new/15.2.0/
  whats-new.json
  1-media-gen.webp
  2-active-projects.webp
```

```json
{
  "pictures": [
    {
      "file": "1-media-gen.webp",
      "title": "Media Gen shows your pictures first",
      "text": "The box where you say what to make stays at the bottom."
    }
  ],
  "summary": ["**A Download button on every file.** Pictures, films and documents all have one."]
}
```

- Three to five pictures, the best thing first. Each shows one new thing, in a test copy with
  made-up chats, never a real one.
- 1600 x 1000 (16:10), dark, WebP, under 300 KB each.
- A title of 2 to 6 words, and at most one sentence of text.
- Up to five lines of summary, for what has no picture.
- The build works out each picture's checksum and the app shows no other picture, so a picture can't
  be changed after the release.

See it before the release:
`GHOSTEX_NATIVE_MODAL_DEMO=whats-new cargo run --bin native-modal-demo` in `apps/desktop`. A test
copy reads the pictures from `GHOSTEX_WHATS_NEW_DIR=<repository>/whats-new`.
