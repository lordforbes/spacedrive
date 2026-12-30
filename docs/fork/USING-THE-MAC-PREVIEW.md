# Using Spacedrive DA Preview on an Apple Silicon Mac

This independent fork focuses on adding and browsing storage. Version 0.1.0 is an independent storage-browser preview; it is not a completed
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
Version 0.1.0 was verified with an authenticated, signed and encrypted SMB test
share mounted on macOS, including browsing, search, opening files and restart
persistence. Individual NAS products and provider clients can behave differently.

## Cloud folders

Use the provider's Mac application to make its folder available first. Select the
local folder through the same picker. Download a small test folder through the
provider before the first trial. Online-only placeholders may not be readable or
indexed like ordinary files; this preview does not guarantee their hydration.

This release does not add direct Google Drive, OneDrive, Dropbox or other cloud
account authentication. Those integrations are a later milestone.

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
