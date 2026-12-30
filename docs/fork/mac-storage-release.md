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

Current validation: 176 native library/binary tests pass (3 pre-existing ignored
cases), and the real-daemon two-source acceptance passes on disposable local
roots. The separate SMB run stalled in macOS filesystem I/O before launching
its daemon and is not a pass. Cleanup of that test mount requires administrator
unmounting. A core wire-contract test is still building. The packaged UI review
and final release gate remain open.

## Build and package locally

```sh
cargo test --manifest-path apps/native/Cargo.toml --locked \
  -p sd-native-services -p sd-native-model -p sd-native-sidebar \
  -p sd-native-explorer -p sd-native --lib --bins
cargo build --manifest-path apps/native/Cargo.toml --locked \
  -p sd-native --bin spacedrive-native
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
