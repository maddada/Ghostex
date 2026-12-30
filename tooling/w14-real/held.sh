# held.sh   sourced after rig.sh: the updater reads a copy of the feed on this throwaway Mac, so an update can be tried before a release is public.
# The entry and its signature are the release's own (artifact in $RUNNER_TEMP/signed); only the address of the disk image is changed to this Mac. Without an artifact the public entry of TO is used the same way
H="$W/held"; mkdir -p "$H"; A="$RUNNER_TEMP/signed"; D=$(find "$A" -name "ghostex-$TO-*.dmg" 2>/dev/null | head -1)
PUB=https://raw.githubusercontent.com/maddada/Ghostex/main/appcast.xml
if [ -n "$D" ] && [ ! -e "$A/appcast.xml" ]; then cp "$D" "$H/new.dmg"; /usr/bin/curl -fsSL -o "$H/pub.xml" "$PUB"   # a build that publishes nothing has no entry: made from the newest public one, WITHOUT a feed signature
	hdiutil attach -quiet -nobrowse -readonly -mountpoint "$W/mnt" "$D" </dev/null; B=$(/usr/libexec/PlistBuddy -c 'Print CFBundleVersion' "$W/mnt/Ghostex.app/Contents/Info.plist"); hdiutil detach -quiet "$W/mnt"
	/usr/bin/python3 -I - "$H" "$TO" "$B" <<'P'
import os, re, sys
d, to, build = sys.argv[1:]; s = open(d + "/pub.xml").read(); i = re.search(r"<item>.*?</item>", s, re.S)[0]
n = re.sub(r"(<sparkle:shortVersionString>)[^<]*", r"\g<1>" + to, re.sub(r"(<sparkle:version>)[^<]*", r"\g<1>" + build, i)); n = re.sub(r"<title>[^<]*", "<title>" + to, n)
n = re.sub(r"<enclosure[^>]*>", '<enclosure url="x" length="%d" type="application/octet-stream" note-edSignature="none"/>' % os.path.getsize(d + "/new.dmg"), n)
open(d + "/all.xml", "w").write(s[: s.index("<item>")] + n + "\n</channel></rss>\n")
P
	say "      no signed feed entry in this build: the updater has only the app's own signature to go by"
elif [ -n "$D" ]; then cp "$D" "$H/new.dmg"; cp "$A/appcast.xml" "$H/all.xml"; else fetch "$TO"; cp "$W/ghostex-$TO-arm64.dmg" "$H/new.dmg"; /usr/bin/curl -fsSL -o "$H/all.xml" "$PUB"; fi
/usr/bin/python3 -I - "$H" "$TO" <<'P'; ok $? "the held feed names $TO, with the length of the disk image"
import os, re, sys
d, to = sys.argv[1:]; s = open(d + "/all.xml").read(); s = s.split("<!-- sparkle-signatures")[0]
items = [i for i in re.findall(r"\s*<item>.*?</item>", s, re.S) if "<sparkle:shortVersionString>%s<" % to in i]
assert len(items) == 1, len(items)
i = re.sub(r"\s*<sparkle:deltas>.*?</sparkle:deltas>", "", items[0], flags=re.S); e = re.search(r"<enclosure[^>]*>", i)[0]
assert 'length="%d"' % os.path.getsize(d + "/new.dmg") in e and "edSignature=" in e, e
i = i.replace(e, re.sub(r'url="[^"]*"', 'url="http://localhost:58995/new.dmg"', e))
i = re.sub(r"\s*<sparkle:releaseNotesLink>.*?</sparkle:releaseNotesLink>", "", i, flags=re.S)
open(d + "/appcast.xml", "w").write(s[: s.index("<item>")] + i.strip() + "\n    </channel>\n</rss>\n")
P
( cd "$H"; nohup /usr/bin/python3 -I -m http.server 58995 --bind 127.0.0.1 >"$OUT/held-server.txt" 2>&1 </dev/null & ); sleep 1; /usr/bin/curl -fsS http://localhost:58995/appcast.xml | grep -q "edSignature"; ok $? "the held feed answers"
defaults write com.madda.ghostex.host SUFeedURL http://localhost:58995/appcast.xml
