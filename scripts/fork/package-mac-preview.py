#!/usr/bin/env python3
"""Package our native client and updated daemon beside the pinned upstream CLI.

The upstream app is read only. The output is locally ad-hoc signed; it is not
notarized and is not represented as an official Spacedrive distribution.
"""
import argparse
import hashlib
import json
import plistlib
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
UPSTREAM = "628114d17c1789bdcccabf1991c5f14793d921a4"
VERSION = "0.2.2"


def run(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True).strip()


def digest(path):
    return hashlib.file_digest(path.open("rb"), "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sidecars", type=Path, required=True, help="verified upstream Spacedrive Native.app")
    parser.add_argument("--binary", type=Path, default=ROOT / "apps/native/target/release/spacedrive-native")
    parser.add_argument("--daemon", type=Path, default=ROOT / "target/release/sd-daemon", help="daemon built from this fork with direct cloud support")
    parser.add_argument("--daemon-revision", help="source commit used to build the daemon; defaults to HEAD")
    parser.add_argument("--notices", type=Path, default=ROOT / "dist/dependency-notices")
    parser.add_argument("--out", type=Path, default=ROOT / "dist/da-preview")
    args = parser.parse_args()
    with (args.sidecars / "Contents/Info.plist").open("rb") as stream:
        upstream_info = plistlib.load(stream)
    if upstream_info.get("SDNativeSha") != UPSTREAM[:8]:
        raise SystemExit("Sidecars do not match the pinned upstream baseline; rebuild or validate the new baseline first")
    if not args.binary.is_file() or not args.daemon.is_file():
        raise SystemExit("Build both the native binary and this fork’s daemon first")
    if not (args.notices / "inventory.json").is_file():
        raise SystemExit("Generate dependency notices before packaging")
    # Verify upstream signatures before copying; never modify the upstream app.
    for name in ("sd-cli",):
        subprocess.run(["codesign", "--verify", "--strict", str(args.sidecars / "Contents/MacOS" / name)], check=True)
    app = args.out / "Spacedrive DA Preview.app"
    if app.exists():
        raise SystemExit(f"Output already exists: {app}. Select a new --out directory.")
    macos, resources = app / "Contents/MacOS", app / "Contents/Resources"
    macos.mkdir(parents=True)
    resources.mkdir()
    shutil.copy2(args.binary, macos / "spacedrive-native")
    shutil.copy2(args.daemon, macos / "sd-daemon")
    shutil.copy2(args.sidecars / "Contents/MacOS/sd-cli", macos / "sd-cli")
    subprocess.run(["codesign", "--force", "--sign", "-", str(macos / "sd-daemon")], check=True)
    shutil.copy2(ROOT / "apps/native/bundle/icon.icns", resources / "icon.icns")
    for name in ("LICENSE", "NOTICE"):
        shutil.copy2(ROOT / name, resources / name)
    shutil.copy2(ROOT / "docs/fork/USING-THE-MAC-PREVIEW.md", resources / "PREVIEW.md")
    shutil.copytree(args.notices, resources / "ThirdPartyLicenses")
    shutil.copy2(ROOT / "docs/fork/RELEASE-0.2.2.md", resources / "RELEASE-NOTES.md")
    revision = run("git", "rev-parse", "HEAD")
    info = dict(
        CFBundleName="Spacedrive DA Preview", CFBundleDisplayName="Spacedrive DA Preview",
        CFBundleIdentifier="com.digitalass.spacedrive", CFBundleExecutable="spacedrive-native",
        CFBundleIconFile="icon", CFBundlePackageType="APPL",
        CFBundleShortVersionString=VERSION, CFBundleVersion="5", SDNativeSha=revision[:8],
        LSMinimumSystemVersion="13.0", NSHighResolutionCapable=True,
        NSDesktopFolderUsageDescription="Browse folders you choose to add to your library.",
        NSDocumentsFolderUsageDescription="Browse folders you choose to add to your library.",
        NSDownloadsFolderUsageDescription="Browse folders you choose to add to your library.",
        NSNetworkVolumesUsageDescription="Browse mounted NAS shares you choose to add.",
        NSRemovableVolumesUsageDescription="Browse external drives you choose to add.",
    )
    with (app / "Contents/Info.plist").open("wb") as stream:
        plistlib.dump(info, stream)
    subprocess.run(["codesign", "--force", "--sign", "-", str(macos / "spacedrive-native")], check=True)
    manifest = dict(
        fork="https://github.com/lordforbes/spacedrive", revision=revision,
        dirty=bool(run("git", "status", "--porcelain")),
        sidecar_sources={"sd-cli": UPSTREAM, "sd-daemon": args.daemon_revision or revision},
        profile="release-optimized", architecture=run("lipo", "-archs", str(macos / "spacedrive-native")),
        signing="ad-hoc", notarized=False,
        # Signing the outer bundle rewrites the main executable's signature.
        # Sidecars are signed before sealing this manifest, so their hashes are stable.
        sidecar_binaries={name: digest(macos / name) for name in ("sd-daemon", "sd-cli")},
        source_url=f"https://github.com/lordforbes/spacedrive/tree/{revision}",
        dependencies="ThirdPartyLicenses/inventory.json",
        rustc=run("rustc", "--version"),
        native_minimum_macos="13.0",
        build_flags=dict(opt_level=2, lto="off", codegen_units=16),
        native_copyleft_components=["zlog", "ztracing", "ztracing_macro"],
    )
    (resources / "build-manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    # The updated daemon, client and outer app are ad-hoc signed. The pinned
    # CLI retains its upstream signature. No quarantine or Gatekeeper bypass.
    subprocess.run(["codesign", "--force", "--sign", "-", str(app)], check=True)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)], check=True)
    archive = args.out / f"Spacedrive-DA-Preview-{VERSION}-arm64.zip"
    subprocess.run(["ditto", "-c", "-k", "--keepParent", str(app), str(archive)], check=True)
    archive_hash = digest(archive)
    archive.with_suffix(".zip.sha256").write_text(f"{archive_hash}  {archive.name}\n")
    # Final executable hashes live outside the signed bundle, avoiding a
    # circular dependency between its manifest and the code signature.
    release_manifest = dict(manifest, version=VERSION,
        binaries={p.name: digest(p) for p in macos.iterdir()},
        archive=archive.name, archive_sha256=archive_hash)
    (args.out / "release-manifest.json").write_text(json.dumps(release_manifest, indent=2) + "\n")
    print(archive)


if __name__ == "__main__":
    main()
