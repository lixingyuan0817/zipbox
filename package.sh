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

if [ -e "$destination" ]; then
    mkdir "$staging/previous"
    mv "$destination" "$staging/previous/"
fi
mv "$bundle" "$output/"
printf 'Packaged %s\n' "$destination"
