# Spacedrive DA: first Mac release

User-approved scope: Apple Silicon macOS; local folders and drives, mounted NAS
shares, and cloud-provider folders already available through macOS. Direct
provider authentication is a later milestone. This is an independent fork,
not an official Spacedrive release. Preserve upstream licenses and attribution.

## Acceptance gates

- Add a folder with the system picker; cancellation changes nothing.
- Call the existing `sources.track` operation and show errors and progress honestly.
- Keep catalogs in the app's library; adding storage does not move source files.
- Show sources together in Locations, browse them, and search across the library.
- Connect the explorer session to the daemon's paged listing, including navigation,
  sorting, refresh, permission failures and disconnected-share failures.
- Open local files through macOS without invoking a shell.
- Preserve the user's upstream app and data; distribute as Spacedrive DA Preview
  with a separate app identifier, daemon instance and data directory.
- Prove two source roots, persistence across restart, rejected paths and unchanged
  source-file contents against a real daemon. Test the UI against in-memory
  clients and inspect the packaged Mac app.
- Package an Apple Silicon app and checksums. Report signing/notarization status
  explicitly. Never describe an ad-hoc signed local build as Developer ID signed.

## Order

1. Establish the build baseline and existing core/source contracts.
2. Wire source addition and the live explorer using existing daemon operations.
3. Verify on disposable local sources; test a mounted NAS fixture if available.
4. Package, launch, and document the independently named preview.
5. Push the feature branch to the user's existing fork with test evidence.

## Limits

This milestone is a usable storage-browser preview, not completion of all
upstream UI parity, remote device pairing, file mutation tools, cloud OAuth,
or production data-safety assurance. Cloud placeholders may need downloading
through their provider; a searchable catalogue does not guarantee offline bytes.

## Work in this branch

- Source addition uses the native folder picker and existing `sources.track`.
- Local, mounted-share and provider-synced roots appear together in Locations.
- The pane now reads the daemon session instead of independently listing Home.
- List and grid share navigation, paging, sorting and live refresh state.
- File opening resolves a local path through the daemon and delegates to macOS.
- Library installation binds the session explicitly, outside render.
- The app's developer event overlay is removed from the product window.
- The GPUI runtime-shader feature supports building with Command Line Tools,
  without requiring the offline Metal compiler from a full Xcode installation.

Validated release 0.1.1: 176 native library/binary tests pass (3 pre-existing
ignored cases), all 25 core wire-contract tests pass, and the real-daemon
acceptance passes on both local roots and a Mac-mounted authenticated SMB share.
The packaged UI was checked for source addition, nested browsing, history,
list/grid views, file opening and combined local/NAS search. Clean unmount marks
the NAS source offline without hanging the app. The first guest-only fixture
stalled and required administrator cleanup; it is not counted as a pass. The
replacement fixture requires authenticated, signed and encrypted SMB, and uses
a soft test mount. No administrator cleanup was needed for that fixture.

Locations precedes Places in this fork so newly added storage stays visible.
The native grid now uses the provider's folder-aware `row_icon` method.

This is an optimized, locally ad-hoc signed Apple Silicon preview. It is not
Developer ID signed or notarized. The package includes dependency source-license
notices; zlog, ztracing and ztracing_macro are GPL-3.0-or-later components of the
native UI. Project files retain their upstream notices. Binary delivery is local
to this Mac; source changes are pushed to the user's public fork.

## Build and package locally

```sh
cargo test --manifest-path apps/native/Cargo.toml --locked \
  -p sd-native-services -p sd-native-model -p sd-native-sidebar \
  -p sd-native-explorer -p sd-native --lib --bins
MACOSX_DEPLOYMENT_TARGET=13.0 CARGO_PROFILE_RELEASE_LTO=off \
  CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_OPT_LEVEL=2 \
  cargo build --manifest-path apps/native/Cargo.toml --locked --release \
  -p sd-native --bin spacedrive-native
cargo metadata --manifest-path apps/native/Cargo.toml --locked --format-version 1 \
  --filter-platform aarch64-apple-darwin > /tmp/spacedrive-native-metadata.json
cargo metadata --locked --format-version 1 --filter-platform aarch64-apple-darwin \
  > /tmp/spacedrive-core-metadata.json
python3 scripts/fork/dependency-notices.py \
  --metadata /tmp/spacedrive-native-metadata.json \
  --metadata /tmp/spacedrive-core-metadata.json --out dist/dependency-notices
python3 scripts/fork/package-mac-preview.py \
  --sidecars "/Applications/Spacedrive Native.app" --out dist/da-preview
```

The packaging script requires upstream sidecars from pinned commit
`628114d17c1789bdcccabf1991c5f14793d921a4`. It verifies their signatures and
copies them without modifying the upstream app. The native UI is built from
this branch. The build manifest records both revisions and whether the tree
was dirty. The outer app and our UI receive local ad-hoc signatures; no Apple
Developer credentials are assumed and no macOS security protections are changed.

Real-daemon checks:

```sh
SD_TEST_DAEMON="/Applications/Spacedrive Native.app/Contents/MacOS/sd-daemon" \
  cargo test --manifest-path apps/native/Cargo.toml --locked \
  -p sd-native-services --test storage_daemon -- --ignored
```

`SD_TEST_NAS_ROOT` optionally selects an already mounted, disposable NAS test
location. The test creates a temporary subtree there and removes that subtree
when it exits normally. Do not point it at an unstable mount. It does not log
or require NAS credentials.
