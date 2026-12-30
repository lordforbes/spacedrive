# Using Spacedrive DA Preview on an Apple Silicon Mac

This independent fork focuses on adding and browsing storage. Version 0.2.0 adds direct cloud connections. It is an independent storage-browser preview, not a completed
upstream release or a production document management system. The original Spacedrive Native app can remain installed.

## Add storage

1. Open **Spacedrive DA Preview**.
2. Choose **Add folder or drive…** near the bottom of the sidebar.
3. Select a folder or the root of a mounted drive and confirm the selection.
4. The source appears under **Locations**. Choose it to browse; double-click
   folders to enter them, and use the back/forward controls to return.
5. Use the view button for grid/list. Search can cover the current folder or
   the whole library, including other sources you have added.

Adding a source leaves its files in place. The initial capture records names and
metadata, with the catalog stored on the Mac. It does not hash every source file.
Opening a file or requesting a preview can still read its contents.

## NAS

In Finder choose **Go → Connect to Server…** (Command-K), enter your NAS share
address, such as `smb://nas.example/share`, and authenticate there. Then use the
preview's folder picker to choose that mounted share, normally under `/Volumes`.
The NAS login remains with macOS; this app does not request it.

The NAS must be reachable to read its files. A retained index is not a backup.
Do not assume an offline or disconnected source's bytes are available locally.
Version 0.1.1 was verified with an authenticated, signed and encrypted SMB test
share mounted on macOS, including browsing, search, opening files and restart
persistence. Individual NAS products and provider clients can behave differently.

## Direct cloud accounts

Choose **Cloud connections…** near the bottom of the sidebar. This opens a
short-lived setup page served only on this Mac. Keep it open during sign-in.

For Google Drive or OneDrive, enter a connection name and select the provider.
Sign in on the provider's own page and review its read-access consent. The app
never asks for your account password. After authorization and a metadata access
check, return to the app and choose the connection in the sidebar. Google Drive
shows My Drive, Shared with me and Shared drives. OneDrive shows the signed-in
user's drive; standalone SharePoint site discovery is not included.

The DA administrator must first provide the private desktop OAuth configuration
and enable the relevant API. These configurations are outside the application
bundle. Provider testing limits, organisational policies and account consent
still apply; an administrator's portal sign-in does not connect a user's drive.

For Cloudflare R2, select its preset and enter the account ID, bucket and an
Object Read only access key scoped to that bucket. The preset uses the R2 S3
endpoint and region `auto`. For another S3-compatible service, enter its bucket,
region, endpoint and read-only S3 credentials. Enter keys only on the local page,
not in chat. The connection needs ListObjectsV2 and GetObject permission, not
permission to discover all buckets. Choose **Done** when finished to close the
local setup server; it also expires automatically after 15 minutes.

Folder browsing retrieves names and metadata without syncing, downloading
thumbnails or building a whole-account index. Search remains for indexed local
and mounted sources. A large folder's immediate-child metadata is collected
before the current client page is displayed; very large folders can be slow.

Double-click a file to open it. Google-native documents open in Google's web
viewer. Other selected files download to a private, read-only local cache before
opening in the Mac's default application. The limit is 512 MiB per file and
2 GiB total. Copies older than seven days are removed during a later open, and
older copies can be removed sooner to make space. Save a separate copy to edit;
changes are not uploaded. Cloud Quick Preview is not provided in this milestone.

Use **Cloud connections…** to disconnect an account. This removes its connection
and encrypted saved credentials, leaving remote files intact. Already opened
cached copies can remain until cache cleanup. Reconnect through the same setup
page if a provider revokes access. Cloud upload, rename, delete and editing sync
are outside this preview.

## Locally synced cloud folders

The existing folder picker also accepts a provider's locally synced folder.
Online-only placeholders depend on the provider's Mac client and may not behave
like ordinary local files. Use a direct cloud connection to browse without that
provider client or a local synchronization folder.

## Data and troubleshooting

The independent app identifier is `com.digitalass.spacedrive`; its data is under
`~/Library/Application Support/Spacedrive DA Preview`, in daemon instance
`da-preview`. It does not use the upstream test app's library.

Close a window to leave the app running. Quit the app to stop a daemon it started.
The bundled CLI can inspect the same instance explicitly:

```sh
cli="/Applications/Spacedrive DA Preview.app/Contents/MacOS/sd-cli"
"$cli" --data-dir "$HOME/Library/Application Support/Spacedrive DA Preview" \
  --instance da-preview sources list
```

The CLI's `sources untrack --help` explains removal from the catalog. Removing a
registration is distinct from deleting original files or deleting its retained
catalog. Keep backups before using any file-management preview on valuable data.

Local packages are ad-hoc signed, not Developer ID signed or notarized. They are
intended for local review. Do not disable macOS security protections to install
packages received from others.
