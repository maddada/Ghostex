#!/usr/bin/env bash
# Builds the Mac disk images: today's drag-to-Applications one (macos.sh) and the small installer's (macos-installer.sh).
# Sourced after common.sh. Moved out of macos.sh unchanged on 2026-12-26, except that the staged folder, the output and
# the picture are arguments now.
DMG_SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# CDXC:Onboarding 2026-11-11 DECISION:
# User, on the first-run page (step 1, install): the DMG window shows a drag-to-Applications picture,
# "a nice looking picture matching ghostex.dev". The picture is tooling/release-gpui/dmg/background.tiff
# (1x and 2x in one TIFF, from the first-run art thread's dmg-with-instruction PNGs; to change it, replace
# that file with `tiffutil -cathidpicheck new.png new@2x.png -out a.tiff && tiffcp -r 16 -c jpeg:r:92 a.tiff
# tooling/release-gpui/dmg/background.tiff`, 660 by 400 points, RGB 4:4:4 JPEG-in-TIFF). Finder reads the window size, icon places
# and background from a .DS_Store that points into the mounted volume, so it is written on the read-write
# image, mounted out of sight (-nobrowse), by dmg/layout.py with the two packages dmgbuild uses, vendored
# unchanged in dmg/vendor/ (no network during the release).
# CDXC:Release 2026-11-11 DECISION: the background is best effort (the coordinator, for tonight's release:
# "the release must not fail on it"). Any failure (no python3, the vendored packages, the mount, the
# layout script) prints one warning, removes what the attempt made (the staged .background, a mount, the
# half-made image) and builds the plain image exactly as before the background existed; only a layout that
# finished may change the image. A failure of the plain `hdiutil create` itself is the retry loop's, as before.
DMG_LAYOUT_MOUNT=""

release_gpui_dmg_layout_cleanup() {
	local stage="$1" rw_image="$2"
	if [[ -n "$DMG_LAYOUT_MOUNT" ]]; then
		release_gpui_forget_mounted_app "$DMG_LAYOUT_MOUNT"
		hdiutil detach -quiet "$DMG_LAYOUT_MOUNT" 2>/dev/null ||
			hdiutil detach -quiet -force "$DMG_LAYOUT_MOUNT" 2>/dev/null || true
		rmdir "$DMG_LAYOUT_MOUNT" 2>/dev/null || true
		DMG_LAYOUT_MOUNT=""
	fi
	rm -rf "$stage/.background"
	rm -f "$rw_image"
}

# The read-write image with the background and the window layout. Returns non-zero, with the reason in
# DMG_LAYOUT_FAILURE, at the first step that fails; it runs inside an `if`, where `set -e` does not apply.
release_gpui_dmg_rw_image_with_layout() {
	local stage="$1" rw_image="$2" picture="$DMG_SCRIPT_DIR/dmg/$3" volume="$4"
	DMG_LAYOUT_FAILURE=""
	command -v python3 >/dev/null || {
		DMG_LAYOUT_FAILURE="python3 is not on PATH"
		return 1
	}
	[[ -f "$picture" && -f "$DMG_SCRIPT_DIR/dmg/layout.py" ]] || {
		DMG_LAYOUT_FAILURE="$picture or dmg/layout.py is missing"
		return 1
	}
	rm -rf "$stage/.background"
	mkdir "$stage/.background" &&
		cp "$picture" "$stage/.background/background.tiff" &&
		chflags hidden "$stage/.background" || {
		DMG_LAYOUT_FAILURE="the background could not be staged"
		return 1
	}
	hdiutil create -volname "$volume" -srcfolder "$stage" -fs APFS -format UDRW "$rw_image" || {
		DMG_LAYOUT_FAILURE="hdiutil create failed"
		return 1
	}
	DMG_LAYOUT_MOUNT="$(mktemp -d "$(dirname "$stage")/mount-XXXXXX")" || {
		DMG_LAYOUT_FAILURE="no mount folder"
		return 1
	}
	hdiutil attach -quiet -nobrowse -noautoopen -noverify -mountpoint "$DMG_LAYOUT_MOUNT" "$rw_image" || {
		DMG_LAYOUT_FAILURE="the read-write image did not mount"
		return 1
	}
	# -B: no __pycache__ written into the checkout's dmg/vendor/.
	python3 -I -B "$DMG_SCRIPT_DIR/dmg/layout.py" "$DMG_LAYOUT_MOUNT" || {
		DMG_LAYOUT_FAILURE="dmg/layout.py failed"
		return 1
	}
	sync
	release_gpui_forget_mounted_app "$DMG_LAYOUT_MOUNT"
	hdiutil detach -quiet "$DMG_LAYOUT_MOUNT" || {
		DMG_LAYOUT_FAILURE="the read-write image did not unmount"
		return 1
	}
	rmdir "$DMG_LAYOUT_MOUNT" 2>/dev/null || true
	DMG_LAYOUT_MOUNT=""
	rm -rf "$stage/.background"
}

# The read-write image the DMG is converted from: with the background when that works, otherwise the
# plain one, made the way it was before the background existed.
release_gpui_dmg_rw_image() {
	local stage="$1" rw_image="$2" picture="$3" volume="$4"
	if release_gpui_dmg_rw_image_with_layout "$stage" "$rw_image" "$picture" "$volume"; then
		echo "DMG window background added."
		return 0
	fi
	echo "warning: DMG window background skipped ($DMG_LAYOUT_FAILURE); building the DMG without it." >&2
	release_gpui_dmg_layout_cleanup "$stage" "$rw_image"
	hdiutil create -volname "$volume" -srcfolder "$stage" -fs APFS -format UDRW "$rw_image"
}

# release_gpui_build_dmg <staged folder> <read-write image> <finished .dmg> <picture in dmg/> <volume name>
#
# CDXC:Release 2026-12-27 WHY: the two disk images have different volume names. Finder looks for a window's picture by volume name, so with today's image still open the installer's window, then called Ghostex too, showed "Drag Ghostex to Applications" (seen on macOS 15, 26 and 27).
# CDXC:Release 2026-08-22:
# `hdiutil create` attaches a device to read the staging folder, and another
# process on the runner — Spotlight indexing the stage it has just seen appear,
# or a leftover attachment — can hold it and fail the whole macOS build with
# "Resource busy" minutes after the app was signed and validated. 7.13.0 lost a
# 30-minute build to exactly that, and the retry produced the DMG. Bounded, and
# the partial image is removed first so a retry never reads a stale file.
# CDXC:Release 2026-10-22 WHY: ULMO (LZMA) instead of the default UDZO (zlib) took the 10.28.0 DMG from 110.6 MB to 76.4 MB; ULMO opens on macOS 10.15 and later, well under the app's 15.0 minimum, and Sparkle updates mount the same DMG. Building a read-write APFS image and converting it replaces the one-step `hdiutil create -format ULMO` (2026-10-20), which left about 3 MB of unused gaps: on the 10.29.0 app the one-step DMG was 76.2 MB, build-then-convert with the default 1 MiB chunks 72.7 MB, and with 4 MiB chunks 68.8 MB. `udif-chunk-size` counts 512-byte sectors and is undocumented (found in the DiskImages framework); hdiutil accepts 512 to 2,097,152, but the reader rejects chunks above 4 MiB, so 8192 is the ceiling. hdiutil silently ignores image keys it does not know, so an hdiutil without this key still produces a valid DMG with 1 MiB chunks. The volume must stay case-insensitive APFS: release-final-verify.mjs opens the mounted app as `ghostex.app`.
# CDXC:Release 2026-10-22 DECISION: the user chose 4 MiB LZMA chunks (`-imagekey udif-chunk-size=8192`) knowing it relies on an undocumented hdiutil key. The mount test applies to supported macOS versions, now 15.0 and later.
release_gpui_build_dmg() {
	local stage="$1" rw_image="$2" dmg="$3" picture="$4" volume="$5" attempt
	for attempt in 1 2 3; do
		rm -f "$rw_image" "$dmg"
		if release_gpui_dmg_rw_image "$stage" "$rw_image" "$picture" "$volume" &&
			hdiutil convert "$rw_image" -format ULMO -imagekey udif-chunk-size=8192 -o "$dmg"; then
			break
		fi
		if [[ "$attempt" == 3 ]]; then
			echo "hdiutil create/convert failed after $attempt attempts" >&2
			exit 1
		fi
		echo "hdiutil create/convert failed (attempt $attempt); retrying" >&2
		sleep "$((attempt * 10))"
	done
	rm -f "$rw_image"
}
