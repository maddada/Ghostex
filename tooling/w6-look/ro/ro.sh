#!/bin/bash
# ro.sh   the repair's own code on the real Browser archive: before, after, a flag that can't go, a link out of the folder. Every folder is new.
set -u; W="$RUNNER_TEMP/w6"; mkdir -p "$W/out"; R="$W/out/ro.txt"; say() { echo "$*" | tee -a "$R"; }; ok() { if [ "$1" = 0 ]; then say "PASS  $2"; else say "FAIL  $2"; fi; }
cd "$(dirname "$0")" && cargo build -q 2>&1 | tee -a "$R"; B="$PWD/target/debug/ro"; [ -x "$B" ]; ok $? "the repair's code builds on macOS $(sw_vers -productVersion)"
A=$(find "$W/got" -name 'cef-*darwin-arm64.tar.xz' | head -1); un() { mkdir "$W/$1"; tar -xJf "$A" -C "$W/$1"; }; F="Chromium Embedded Framework.framework"; ro() { find "$1" -type f ! -perm -u+w | wc -l | tr -d ' '; }; marks() { xattr -lr "$1" 2>/dev/null | grep -c quarantine; }
un a; say "NOTE  $(basename "$A"): $(find "$W/a" -type f | wc -l | tr -d ' ') files, read-only: $(ro "$W/a")"
xattr -dr com.apple.quarantine "$W/a" 2>"$W/e.txt"; e=$?; [ $e != 0 ]; ok $? "as it was: xattr alone ends with $e: $(cut -c1-40 "$W/e.txt")"
codesign --verify --strict "$W/a/$F" 2>"$W/c0.txt"; c0=$?; say "NOTE  codesign before the repair's step: $c0 $(head -c 150 "$W/c0.txt")"
"$B" "$W/a" >>"$R"; ok $? "with the repair: the archive's folder goes through"; [ "$(ro "$W/a")" = 0 ]; ok $? "every file may be written by its owner"
codesign --verify --strict "$W/a/$F" 2>"$W/c1.txt"; [ $? = $c0 ]; ok $? "the signature check says the same as before: $c0 $(head -c 150 "$W/c1.txt")"
un b; chmod -R u+w "$W/b"; find "$W/b" -type f -print0 | xargs -0 xattr -w com.apple.quarantine '0081;0;Test;'; chmod a-w "$W/b/$F/Resources/gpu_shader_cache.bin"; say "NOTE  marks set: $(marks "$W/b")"
"$B" "$W/b" >>"$R"; ok $? "every file marked, one read-only: goes through"; [ "$(marks "$W/b")" = 0 ]; ok $? "no mark is left"
un c; chmod -R u+w "$W/c"; f="$W/c/$F/Resources/gpu_shader_cache.bin"; xattr -w com.apple.quarantine '0081;0;Test;' "$f"; chflags uchg "$f"; "$B" "$W/c" >"$W/o.txt"; [ $? != 0 ]; ok $? "a mark that can't go is a failure: $(tail -c 60 "$W/o.txt")"; chflags nouchg "$f"
mkdir "$W/d" "$W/far"; echo x >"$W/far/f"; chmod 400 "$W/far/f"; ln -s "$W/far" "$W/d/link"; ln -s "$W/far/f" "$W/d/file"; "$B" "$W/d" >>"$R"; [ "$(stat -f %Lp "$W/far/f")" = 400 ]; ok $? "a file outside, reached by a link, keeps its rights"
