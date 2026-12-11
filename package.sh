#!/bin/sh
set -eu

if [ "$(uname -s)" != Darwin ]; then
    printf '%s\n' 'Run this script on macOS.' >&2
    exit 1
fi

CDPATH= cd "$(dirname "$0")"
output="$(pwd -P)/target/packages"
mkdir -p "$output"
staging=$(mktemp -d "$output/.zipbox-XXXXXX")
destination="$output/ZipBox.app"
dmg_destination="$output/ZipBox.dmg"
zip_destination="$output/ZipBox.zip"
previous="$staging/previous/ZipBox.app"

cleanup() {
    if [ -e "$previous" ] && [ ! -e "$destination" ]; then
        mv "$previous" "$output/" || return 1
    fi
    rm -rf "$staging"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

cargo build --release --locked --bin zipbox --message-format=json-render-diagnostics > "$staging/cargo.jsonl"
executable=
while IFS= read -r message; do
    case "$message" in
        *'"reason":"compiler-artifact"'*'"executable":"'*)
            candidate=$(printf '%s\n' "$message" | plutil -extract executable raw -expect string -o - -)
            if [ "${candidate##*/}" = zipbox ]; then
                executable=$candidate
                break
            fi
            ;;
    esac
done < "$staging/cargo.jsonl"

if [ ! -x "$executable" ]; then
    printf '%s\n' 'Cargo did not report the macOS zipbox executable.' >&2
    exit 1
fi

bundle="$staging/ZipBox.app"
contents="$bundle/Contents"
resources="$contents/Resources"
mkdir -p "$contents/MacOS" "$resources"
cp -p "$executable" "$contents/MacOS/zipbox"
cp packaging/Info.plist "$contents/Info.plist"
version=$(cargo metadata --locked --no-deps --format-version 1 | python3 -c '
import json
import sys

packages = json.load(sys.stdin)["packages"]
print(next(package["version"] for package in packages if package["name"] == "zipbox"))
')
plutil -replace CFBundleShortVersionString -string "$version" "$contents/Info.plist"
plutil -replace CFBundleVersion -string "${GITHUB_RUN_NUMBER:-1}" "$contents/Info.plist"
cp assets/AppIcon.icns LICENSE README.md "$resources/"
for crate in gpui-pre gpui-pre-apple gpui-pre-d3d11; do
    vendor="vendor/$crate"
    mkdir -p "$resources/$vendor"
    cp "$vendor/LICENSE-APACHE" "$resources/$vendor/"
    for notice in "$vendor"/NOTICE*; do
        if [ -f "$notice" ]; then
            cp "$notice" "$resources/$vendor/"
        fi
    done
done

codesign --force --sign - "$bundle"
codesign --verify --strict "$bundle"

dmg_root="$staging/dmg"
dmg="$staging/ZipBox.dmg"
zip="$staging/ZipBox.zip"
mkdir -p "$dmg_root"
ditto "$bundle" "$dmg_root/ZipBox.app"
ln -s /Applications "$dmg_root/Applications"
hdiutil create -quiet -volname "ZipBox" -srcfolder "$dmg_root" -ov -format UDZO -fs HFS+ "$dmg"
codesign --force --sign - "$dmg"
codesign --verify --strict "$dmg"
ditto -c -k --keepParent "$bundle" "$zip"

if [ -e "$destination" ]; then
    mkdir "$staging/previous"
    mv "$destination" "$staging/previous/"
fi
mv "$bundle" "$output/"
mv -f "$dmg" "$output/"
mv -f "$zip" "$output/"
printf 'Packaged %s\n' "$destination"
printf 'Packaged %s\n' "$dmg_destination"
printf 'Packaged %s\n' "$zip_destination"
