# What's New

The What's New window shows a release's own pictures and words from `whats-new/<version>/`.
The update window shows the same before the release is installed.

Each build carries the words of the newest twelve releases and their parts of `CHANGELOG.md`; older
versions, the coming version's words, and all pictures are fetched from the release's tag on GitHub,
so they don't make the download bigger. A release with only fixes needs no folder: the windows then
show its changelog.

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
- The build works out each picture's checksum, and What's New shows no other picture for the releases
  it carries. The update window can't know the checksums of a release that isn't installed yet.
- The folder has to be in the tag: the update window reads it from there.

See it before the release:
`GHOSTEX_NATIVE_MODAL_DEMO=whats-new cargo run --bin native-modal-demo` in `apps/desktop`, and the
update window with `GHOSTEX_NATIVE_MODAL_DEMO=update-available`. A test
copy reads the pictures from `GHOSTEX_WHATS_NEW_DIR=<repository>/whats-new`.
