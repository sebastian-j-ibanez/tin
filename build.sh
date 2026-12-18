#!/usr/bin/env bash
set -euo pipefail

root="${DESTDIR-}${PREFIX:-$HOME/.local}"
apps="$root/share/applications"
icons="$root/share/icons/hicolor/scalable/apps"
project=$(dirname -- "$0")
assets="$project/assets"
binary="${BINARY-$project/target/release/tin}"

install_variant() {
    local tone=$1 color=$2
    sed "s/#808b99/#$color/" "$assets/tin-logo.svg" |
        install -Dm644 /dev/stdin "$icons/tin-rdp-$tone.svg"
    sed -e "/^Icon=/s/$/-$tone/" -e "/^StartupWMClass=/s/$/-$tone/" \
        -e '/^Type=/a NoDisplay=true' "$assets/tin-rdp.desktop" |
        install -Dm644 /dev/stdin "$apps/tin-rdp-$tone.desktop"
}

usage() {
    echo "Usage: $0 [build|install|uninstall]"
    echo 'Defaults: PREFIX=$HOME/.local, DESTDIR empty, BINARY=target/release/tin'
}

if (( $# > 1 )); then
    usage >&2
    exit 2
fi

case ${1-usage} in
    build)
        cd -- "$project"
        cargo build --release --locked
        ;;
    install)
        install -Dm755 -- "$binary" "$root/bin/tin-rdp"
        install -Dm644 "$assets/tin-rdp.desktop" "$apps/tin-rdp.desktop"
        install -Dm644 "$assets/tin-logo.svg" "$icons/tin-rdp.svg"
        install_variant light f2f5f9
        install_variant dark 111418
        ;;
    uninstall)
        rm -f -- "$root/bin/tin-rdp"
        for name in tin-rdp tin-rdp-light tin-rdp-dark; do
            rm -f -- "$apps/$name.desktop" "$icons/$name.svg"
        done
        ;;
    usage|-h|--help) usage ;;
    *) usage >&2; exit 2 ;;
esac
