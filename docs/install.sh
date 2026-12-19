#!/bin/sh
# Rashy has no published release yet.
#
# This script used to download a DMG, a Windows MSI or a Linux AppImage from
# GitHub Releases. Those files do not exist: there is no signed build and no
# one-line installer. Running this stops before it touches the network and
# points at the source build instead.
#
# https://eniyos.github.io/rashy/#install
set -eu

say() { printf '%s\n' "$*"; }

say "error: Rashy has no published release yet." >&2
say "There is no signed build and no one-line installer to download." >&2
say "" >&2
say "Build from source on macOS 14 or later, Apple silicon:" >&2
say "" >&2
say "  git clone https://github.com/eniyos/rashy" >&2
say "  cd rashy" >&2
say "  make app" >&2
say "  open app/build/Rashy.app" >&2
say "" >&2
say "Needs the Command Line Tools (xcode-select --install) and Python 3.11 or" >&2
say "later, or uv. No Xcode needed." >&2
say "" >&2
say "Steps: https://eniyos.github.io/rashy/#install" >&2
say "Signed builds will be listed when they exist: https://github.com/eniyos/rashy/releases" >&2
exit 1
