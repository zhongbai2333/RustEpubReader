# Build and CI

## Workflow map

| Entry | Checks and output |
| --- | --- |
| `ci.yml`: main/dev pushes, PRs, manual | Version and tool tests, translations, fonts, Rust formatting, Clippy, workspace tests, EPUB comparison, native Windows core tests, Android JVM tests and Release lint, all three platform builds |
| `desktop-build.yml`: reusable | Windows x64/arm64 ZIP, Linux x64/arm64 ZIP, macOS Intel/Apple Silicon DMG |
| `android-build.yml`: reusable | Three per-ABI Release APKs; publishing secrets are optional, otherwise development signing |
| `ios-build.yml`: reusable or manual | Rust core/bridge tests, native Swift logic checks, IPA packaging regressions, ad-hoc signed arm64 simulator Debug app, unsigned arm64 device Release archive and IPA with SHA-256 receipt |
| `performance.yml` on schedule or manual dispatch | Shared Rust core performance probe and its test suite |
| `pr-review.yml`: `run-build` label | Reuses all three builds for the PR head SHA |
| `release.yml`: `v*` tag or manual tag | Requires all three builds; publishes desktop/Android packages and the unsigned iOS IPA; signing instructions appear in the release notes. Checksums, build information and iOS simulator/archive artifacts remain in Actions |

The path filters cover all clients and bridges, `.cargo/**`, `icon/**`,
shared test fixtures, resources, scripts and vendored code. Documentation-only
changes can use manual dispatch. The shared Xcode scheme and local
ONNX Runtime binding sources belong in Git. The ONNX Runtime XCFramework is
downloaded from NuGet and verified before Xcode runs.

## Build caches

Actions restores Cargo downloads and compiled dependencies, Gradle downloads,
the ONNX Runtime XCFramework and the pinned `cargo-ndk` executable. Rust build caches are
separate for each host architecture, compiler and build role or target. The
iOS host checks, simulator and device builds share package downloads but keep
their compiled Rust artifacts separate. Cache paths exclude test reports,
archives, signing keys and user data.

Linux dependency setup caches downloaded `.deb` files. APT still refreshes its
signed package index, resolves current dependencies and installs them normally;
the cache avoids downloading unchanged packages again. Cache keys include the
Ubuntu version, architecture, requested packages and resolved dependency plan.

Cache misses, eviction and dependency or toolchain updates can require a fresh
download or compilation. Checks and packaging always run, including on a cache
hit. The first run after a cache-key change populates the new cache; compare
later runs before claiming a speed improvement. See GitHub's
[cache matching and scope rules](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching).

## Linux desktop dependencies

The release ZIP contains the reader executable and relies on system GTK, audio,
keyboard and graphics libraries. A build passing without starting a window does
not check runtime-loaded libraries. On Ubuntu 24.04, install:

```sh
sudo apt-get install libgtk-3-0t64 libasound2t64 libxkbcommon-x11-0 \
  libegl1 libegl-mesa0 libgl1 libglx-mesa0 libgl1-mesa-dri \
  fonts-noto-cjk fonts-noto-color-emoji
```

`libxkbcommon-x11-0` is needed by the X11 native-window backend; installing only
`libxkbcommon-dev` does not provide it. CJK/emoji fonts supply system fallbacks.
For source builds, also install the development libraries used by the Linux CI
steps: GTK3/GLib/ATK, ALSA, XCB render/shape/xfixes, xkbcommon, EGL/OpenGL, a C/C++
compiler and `pkg-config`. Package names vary across distributions.

## App versions

Use Python 3.9 or newer from any platform; no extra packages are needed:

```sh
python3 scripts/bump-version.py --check
python3 scripts/bump-version.py patch --dry-run
python3 scripts/bump-version.py patch       # increment patch
python3 scripts/bump-version.py minor       # increment minor, reset patch
python3 scripts/bump-version.py major       # increment major, reset minor/patch
python3 scripts/bump-version.py 2.1.0       # choose a greater stable X.Y.Z
python3 scripts/bump-version.py --build-only
```

Each update changes the workspace app version, the desktop's entry in
`Cargo.lock`, Android `APP_VERSION_NAME` / `APP_VERSION_CODE`, and all iOS
`MARKETING_VERSION` / `CURRENT_PROJECT_VERSION` settings. Build numbers increment
automatically; internal Rust library versions and locked dependencies stay as
they are. `--build-only` keeps the displayed app version. `--dry-run` shows the
diff without writing. The script rejects inconsistent starting versions,
downgrades, and missing fields before writing; ordinary write failures roll back
completed writes. Review the resulting diff before committing.

If a local test installation used build-number overrides, pass greater numbers
explicitly. Set both variables below to numbers higher than the installed and
committed values before running this command.

```sh
python3 scripts/bump-version.py --build-only --ios-build "$NEXT_IOS_BUILD" --android-code "$NEXT_ANDROID_CODE"
```

The defaults come from the current project version files, not connected devices or previous
build outputs. Xcode/Gradle command-line overrides still take precedence when
building. This script does not build, sign, install, commit, tag, or publish.

CI checks version consistency and tests the updater. Release builds first require
the tag to equal the source version. To check a proposed release tag locally, set
`RELEASE_TAG` to the intended tag including the `v` prefix, then run
`python3 scripts/bump-version.py --check --tag "$RELEASE_TAG"`. The script leaves
historical examples, test fixtures and third-party versions unchanged.

Desktop and Android update notices compare numeric stable versions, so an older
published release is not offered to a newer test build. Android chooses an APK
matching the device's supported ABIs; if no match exists, it opens the release
page. Desktop ZIP/DMG updates open the official release page for installation by
the user, with an inline confirmation. Packaged archives are never used as raw
executable replacements or compared against the installed executable for hotfixes.
Legacy raw executable replacement remains available on Windows/Linux.

## iOS environment and artifacts

The iOS workflow uses `macos-26` (arm64) and explicitly selects Xcode 26.4.1
for compilation and packaging. Hosted jobs do not boot an iOS Simulator or run
XCTest UI cases.
The [runner label table](https://github.com/actions/runner-images#available-images)
and [installed tools](https://github.com/actions/runner-images/blob/main/images/macos/macos-26-arm64-Readme.md)
are the source for this choice. Do not rely on the runner's default Xcode: the
source references SDK 26 APIs behind runtime availability checks. The minimum
deployment target remains iOS 17.

The Swift check scripts compile and run logic assertions on the macOS host;
they do not open app windows or start an iOS Simulator. Core/bridge tests,
Android JVM tests, formatting, lint and archive/package integrity checks remain
in CI. Native UI interaction, system accessibility settings, real selection
and animation checks are local checks; see [local mobile checks](MOBILE_RUNTIME_CI.md).

Rustup installs `aarch64-apple-ios` and `aarch64-apple-ios-sim`. The build phase
preserves the selected Rust toolchain and honors Cargo's target directory.
Homebrew's matching-source `build-std` path remains a local fallback. Android
`build-std` diagnostics may also need `cargo ndk --link-builtins` to resolve NDK
compiler-runtime symbols such as `__aarch64_cas2_acq_rel`. Use `-Wl,-z,defs` to
reject unresolved native symbols at link time, then verify packaged native-library
provenance and launch the diagnostic APK.
ONNX Runtime comes from pinned Swift package 1.24.2; model weights remain optional
first-use downloads rather than app resources.

An iOS Actions artifact contains:

- `RustEpubReader-iOS-Simulator.zip`: Apple Silicon simulator `.app`, Debug,
  ad-hoc signed for simulator Keychain access.
- `RustEpubReader-iOS-UnsignedArchive.zip`: iPhone/iPad `.xcarchive`, Release,
  arm64, unsigned. It is not an installable IPA.
- `RustEpubReader-iOS-arm64-<version>-unsigned.ipa` and `.ipa.sha256`: physical-device
  Release application under `Payload/<app>.app`, without app signing credentials
  or a provisioning profile. It must be signed before installation.
- `RustEpubReader-iOS-SIGNING.md`: [user signing instructions](../ios/UNSIGNED_IPA.md).
- `BUILD-INFO.txt`: source SHA, caller version label and tool versions.

Build logs upload separately even if a build fails. No Apple credentials are
required for these build checks or unsigned IPA packaging. The packager preserves
embedded frameworks and executable permissions; it rejects simulator/wrong-CPU
executables, app signing metadata and invalid ZIP/checksum data. The publisher
verifies the downloaded IPA before attaching it to a Release. Only application
packages become Release attachments; signing instructions appear in a collapsible
section of the release notes. Checksum receipts and build information remain in
Actions alongside the archive. Developer signing,
provisioning and store submission are not configured.

The Apple workflow runs native logic checks, simulator compilation and unsigned
Release packaging as independent jobs. Its final job requires all three jobs,
checks the source provenance and verifies the transported IPA before uploading
the existing `*-arm64` artifact. Simulator compilation produces an app ZIP; it
does not build the XCTest runner, launch a simulator, or require UI receipts.
Ordinary CI, PR label builds and Release all reuse this boundary. UI scripts
and `ReaderUITests` remain available locally, including all three selection and
Reduce Motion repetitions. Build success does not establish UI or physical-device
acceptance.

All three readers use native rendering. Publication scripts use an embedded
QuickJS interpreter without a WebView, JIT, network, filesystem or account APIs.
Android generates interpreter bindings against the NDK; its build host needs
libclang (provided by the CI LLVM toolchain). Desktop builds need no WebView2 or
WebKitGTK runtime.

For native EPUB image diagnostics and CSS/JavaScript runtime boundaries,
see [EPUB media and interactivity](EPUB_MEDIA_AND_INTERACTIVITY.md). Run native
painting, selection, TalkBack and system Reduce Motion checks locally through
`scripts/check-mobile-runtime.py`. See [local mobile checks](MOBILE_RUNTIME_CI.md)
for isolated data, setting restoration, evidence and exact invocation.

## Local gates

Run these commands at the root of a Git checkout. The iOS and performance
tests use the current commit and Git's file list to verify build inputs.

```sh
python3 scripts/bump-version.py --check
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
python3 scripts/check-i18n.py
python3 scripts/check-font-catalog.py
for suite in scripts/test-*.py; do python3 "$suite" || exit 1; done
python3 -m unittest discover -s ios/Tests -p test_unsigned_ipa.py
git status --short
git diff --check
git diff --cached --check
```

On macOS, select a full Xcode installation with `xcode-select` or set
`DEVELOPER_DIR`. Prepare the local Swift package before invoking Xcode.

```sh
python3 ios/scripts/prepare-onnxruntime.py
ios/scripts/check-layout.sh
ios/scripts/check-oauth.sh
ios/scripts/check-appearance.sh
ios/scripts/check-reading-mode.sh
ios/scripts/check-speech.sh
ios/scripts/check-contents.sh
ios/scripts/check-i18n.sh
xcodebuild -project ios/RustEpubReader.xcodeproj -scheme ReaderPreview \
  -configuration Debug -sdk iphonesimulator \
  -destination 'generic/platform=iOS Simulator' \
  -derivedDataPath target/ios-local/Simulator CODE_SIGN_IDENTITY=- ARCHS=arm64 build
xcodebuild -project ios/RustEpubReader.xcodeproj -scheme ReaderPreview \
  -configuration Release -sdk iphoneos -destination 'generic/platform=iOS' \
  -derivedDataPath target/ios-local/Device \
  -archivePath target/ios-local/ReaderPreview.xcarchive \
  CODE_SIGNING_ALLOWED=NO ARCHS=arm64 archive
version=$(sed -n 's/^APP_VERSION_NAME=//p' android/gradle.properties)
python3 scripts/bump-version.py --check --tag "v$version" || exit 1
ipa="target/ios-local/assets/RustEpubReader-iOS-arm64-v$version-unsigned.ipa"
python3 ios/scripts/package-unsigned-ipa.py pack \
  --archive target/ios-local/ReaderPreview.xcarchive \
  --output-dir target/ios-local/assets --version "v$version"
python3 ios/scripts/package-unsigned-ipa.py verify "$ipa" --checksum "$ipa.sha256"
```

Android uses JDK 21 to align CI with the locally verified environment. The Java
bytecode target remains 17. Both Android workflows explicitly install
`platform-tools`, `platforms;android-35` and `build-tools;36.0.0`; the APK workflow
then installs NDK 26.1.10909125. The setup action v3 defaults to the obsolete
`tools` package, so never omit its `packages` override. See the
[action input defaults](https://github.com/android-actions/setup-android/blob/v3/action.yml).
With SDK configured, run from `android/`:

```sh
./gradlew :pagecurl:testDebugUnitTest :app:testDebugUnitTest :app:lintVitalRelease -x cargoBuild
./gradlew :app:assembleRelease
```

Skipping `cargoBuild` is limited to JVM tests/lint; it is never used for APK
packaging. Native builds use `--locked` and all three Android Rust targets.

### Floating reader checks

The shared navigation and onboarding sample lives in
`core/tests/fixtures/native-reading-modes.epub`. Gradle includes the core fixture
directory in the instrumentation APK. The mobile runner copies the same file
into its isolated iOS installation.

Keep pagination, position restoration and shortcut tests in the normal Rust
and Android test runs. Android's `:pagecurl:testDebugUnitTest` covers a position
restored before the first layout, which can happen when closing the overlay.
Running only the app module's tests misses that regression.

For Android overlay or lifecycle changes, use an isolated API 29+ emulator.
Build the diagnostic app and its instrumentation APK from `android/`.

```sh
./gradlew -PREADER_DIAGNOSTIC_APPLICATION_ID=local.reader.floating \
  :app:assembleDebug :app:assembleDebugAndroidTest
```

Install the matching ABI's debug APK and the test APK. Enable “Display over
other apps” for the diagnostic app, keep illustrations enabled and select
realistic page turns. Run the following checks on the unlocked emulator.

```sh
for check in floating floating-preview floating-close; do
  adb shell am instrument -w -e check "$check" \
    local.reader.floating.test/com.zhongbai233.epub.reader.ui.reader.IllustrationInstrumentation
done
```

Look for `floating=passed`, `preview=passed` and `close=passed`. The overlay
tests generate their own book in the app cache. They check zoom, dismissal and
the restored reading position. The rendering check alone needs no overlay permission.

For AVKit changes, run the [iOS verification host](../ios/README.md) and
`FloatingReaderUITests` with PiP in the upper right of a portrait iPad simulator.
The button tests depend on system control placement. Verify background narration
and lock-screen controls on a physical device before release. Check desktop
global shortcut conflicts and window focus on each affected window system.

## Commit boundary

Include new source files, tests, client assets and build configuration in source
commits; staging tracked modifications alone can omit required files. Preserve
source icons and pinned Swift package files.

Keep local review reports, screenshots, benchmark output and build logs outside
the source repository or under ignored `target/`. PRs should summarize relevant
checks; CI artifacts retain run-specific logs. Do not transfer `target/`, Gradle
outputs, Android SDK paths, signing keys,
provisioning profiles, books, models, library/settings/journals or failed-transfer
queues into the source commit. GitHub tokens stay in device credential storage.
Local macOS development signing material is outside the repository and is not a
public release identity.

Local check results apply to their exact source snapshot. A new workflow has not
passed GitHub Actions until the source is committed/pushed and the resulting run
succeeds. Previous main-branch runs do not validate uncommitted work. Windows and
Linux runtime acceptance remains separate from builds and macOS-host tests.

PR label builds and ordinary CI do not inherit Android release signing secrets.
The release workflow still passes signing secrets to the reusable Android build.
The Android workflow is reusable only; manually dispatching ordinary CI does not
pass release secrets. A manual dispatch of the controlled release workflow can
pass them. Builds without signing values fall back to development signing.
