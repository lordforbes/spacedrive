# Spacedrive DA Preview 0.1.1

Independent Apple Silicon Mac preview for one catalogue across local folders,
mounted NAS shares, and cloud-provider folders already available through macOS.

## Included

- Add storage with the native folder picker, with cancellation and error feedback.
- Locations lists the sources together above Places.
- Browse nested folders, navigate back and forward, and switch list/grid views.
- Search a folder or the whole library across local and NAS sources.
- Open files in their default Mac applications.
- Keep initial capture to names and metadata, with catalogs on the Mac.
- Use a separate app identity, daemon instance and data directory from upstream.

## Verified

176 native tests pass; three existing tests remain ignored. All 25 core
wire-contract tests pass. Real-daemon acceptance passes on disposable local roots
and on an authenticated, signed and encrypted SMB share mounted on macOS. It
checks duplicate registration, invalid paths, search, browsing, file resolution,
unchanged file contents, catalog placement and cold restart persistence. The
listing check waits for asynchronous directory walks to settle.

Manual checks on macOS 26.7.3 cover source addition, cancellation, local and NAS
browsing, nested navigation, list/grid, combined search, TextEdit opening, saved
sources after app restart, offline marking on unmount and recovery on remount.
The optimized native binary declares macOS 13.0 as its deployment target;
older supported macOS versions have not been exercised on this machine.

## Boundaries

This is a storage-browser preview, not the completed upstream product. Direct
cloud account connections, online-only placeholder hydration, full upstream UI
parity and file mutation workflows are not part of this release. Some upstream
navigation controls remain disabled. Files stay in their original locations;
retained metadata is not a backup of their bytes.

The local package is ad-hoc signed, not Developer ID signed or notarized. It
includes its source revision, the unchanged upstream daemon/CLI revision,
checksums and a conservative dependency license inventory. GPL-3.0-or-later
zlog, ztracing and ztracing_macro are among the native UI's dependencies; their
license texts and source references are included. Upstream project notices are
preserved. This release delivers a build locally on the owner's Mac; it does
not publish a notarized public Mac installer.

The 0.1.0 source checkpoint recorded the main executable's hash before outer
bundle signing, so that metadata did not match the signed executable. It was
caught before installation. Version 0.1.1 keeps the sealed manifest's sidecar
hashes inside the app and records all final binary hashes in the adjacent
`release-manifest.json` after signing. The archive checksum covers the final ZIP.
