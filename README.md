# RyanTheTechMan's Sunbird plugins

This branch contains standalone plugins for stock Sunbird. The SDK is pinned to
Sunbird v0.7.2. Call Fixes' native crates are pinned to the reviewed revision
preserved by `call-fixes-native-deps-20793cc`.

## Install Call Fixes

In stock Sunbird, open **Settings → Sunbird**, choose **Add Repository** in the
plugin catalog, and paste:

```text
RyanTheTechMan/sunbird
```

Install **Call Fixes** from that repository. Approve native-code access if you
trust this build, then restart Discord when Sunbird asks. Sunbird selects and
verifies the adapter for your platform automatically and checks the catalog
for plugin updates. If you installed a local preview under a different name,
remove it before installing the catalog version, then fully quit and reopen
Sunbird.

Call Fixes adds zoom and pan to focused cameras using Discord’s screen-share
controls. **Use full call height** defaults to off. **Lower members when call
controls hide** defaults to on.

Call Fixes 1.1.2 supports Discord Phoenix 2498 on Apple silicon and builds
2498 and 2653 on Windows x64.

## Build a release

Build the companions from `call-fixes/native/Cargo.toml` with Rust 1.98 and the
lockfile. Use an Apple silicon target and a Windows x64 target. Sign the
macOS dylib before packing it so the checksum covers the final file. Use the
pinned Sunbird release's `plugin-pack`, Binaryen's `wasm-opt`, and the Rust
nightly in `rust-toolchain.toml`.

From this checkout, replace the inputs below with the two final binaries:

```sh
python3 call-fixes/package.py \
  --macos-arm64 /path/to/libcall_fixes_native.dylib \
  --windows-x64 /path/to/call_fixes_native.dll \
  --base-url https://github.com/RyanTheTechMan/sunbird/releases/download/call-fixes-v1.1.2 \
  --out dist/call-fixes-v1.1.2
```

Run `check-call-fixes <Discord executable>` from the native workspace to check
the adapter against an actual Phoenix binary. Attach the binaries and the generated `external.json` to a GitHub release
tagged at the source commit. Verify the public asset downloads and checksums,
then mark the release as latest and update the branch catalog. Keep each
release's asset URLs fixed.
