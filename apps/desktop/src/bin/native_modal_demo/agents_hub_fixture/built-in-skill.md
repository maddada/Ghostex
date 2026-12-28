---
name: imagegen
description: Generate or edit raster images.
---

# Image generation

Makes or edits a picture when the task needs one: a photo, a sprite, a mockup or a cut-out with a clear background.

## When to use it

- A brand-new picture for a page, a game or a slide
- A change to a picture the user already has
- Several versions of one picture to pick from

Leave it for **vector art**, icons that already exist as SVG, and anything `matplotlib` draws better.

## Steps

1. Say in one sentence what the picture shows and where it will be used.
2. Pick the size. A page header is usually `1600x900`.
3. Run the helper and look at the result before you show it:

```bash
python scripts/image_gen.py --size 1600x900 --out header.png \
  "A small harbour at dawn, soft light, no people"
```

4. If the text in the picture is wrong, change the words, not the size.

## Sizes

| Use | Size | Background |
| --- | --- | --- |
| Page header | 1600x900 | Filled |
| Sprite | 512x512 | Clear |
| Social card | 1200x630 | Filled |

## Rules

Never put a real person in a picture. Keep the user's own files as they are and save next to them under a new name.
