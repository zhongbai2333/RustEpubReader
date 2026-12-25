#!/bin/sh
set -eu
IOS_ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
I18N_CHECK_OUT=${1:-"$IOS_ROOT/../target/ios-i18n-checks"}
mkdir -p "$I18N_CHECK_OUT/Translations.bundle/i18n"
# Source validation runs in CI and the Xcode packaging phase. This checks the Swift adapter.
cp "$IOS_ROOT/../core/src/i18n/en.json" "$IOS_ROOT/../core/src/i18n/zh_cn.json" "$I18N_CHECK_OUT/Translations.bundle/i18n/"
xcrun swiftc "$IOS_ROOT/Reader/ReaderI18n.swift" "$IOS_ROOT/Tests/I18nChecks.swift" -o "$I18N_CHECK_OUT/i18n-checks"
"$I18N_CHECK_OUT/i18n-checks" "$I18N_CHECK_OUT/Translations.bundle"
