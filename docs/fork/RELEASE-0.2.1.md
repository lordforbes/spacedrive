# Spacedrive DA Preview 0.2.1

Fixes a live-test failure where periodic physical-disk discovery removed direct
cloud adapters from memory. Saved account credentials survived, but the sidebar
showed the connection offline and folder queries failed. Cloud adapters now
retain their independent lifecycle; genuinely unmounted NAS and external disks
still leave the live mount inventory normally.

Includes the read-only cloud features and limits described in RELEASE-0.2.0.md.
No permission, credential format or database schema change is required. This is
an independent, locally ad-hoc signed Mac preview, not a notarized official build.
Live-provider results are recorded separately in validation evidence.

An independent Apple Silicon Mac preview with direct, read-only cloud browsing.
This is not an official Spacedrive release. It is locally ad-hoc signed, not
Developer ID signed or notarized.

- **Cloud connections…** opens a short-lived local setup page for Google Drive,
  OneDrive, Cloudflare R2 and S3-compatible storage.
- Google Drive supports My Drive, Shared with me and Shared drives. OneDrive
  uses delegated access to the signed-in user's drive; shared items are followed
  only when that same read permission allows them. Standalone SharePoint site
  discovery is not included.
- Browse names and metadata without syncing the account or fetching thumbnails.
  Duplicate Google names retain distinct item identities. Account connections
  keep separate credentials, including buckets with the same name on different
  endpoints.
- Opening a binary file downloads only that file to a private cache. Google-native
  documents use Google's web viewer. Cached files are read-only; save a separate
  copy to edit. Cache limits are 512 MiB per selected file and 2 GiB total, with
  older copies cleared as needed or after seven days during the next open.
- OAuth uses the system browser, PKCE, request-state validation and loopback
  callbacks. Tokens are encrypted in the existing library credential store;
  refresh-token rotation is persisted. No account password is collected.
- Cloud connections are read-only at the backend even if supplied S3 credentials
  permit writing. No cloud indexing, upload, rename, delete, whole-account search
  or editing synchronization is offered by this milestone.
- Local folders, mounted NAS shares and existing libraries retain the previous
  preview's workflows. Mounting a NAS share does not sync its contents locally.

The administrator OAuth configurations live outside the app bundle and source
repository, in the owner's private application-support directory. OAuth provider
approval, account consent, API quotas and organisational policies still apply.
The owner must authorize each account before it can be browsed. R2/S3 credentials
are entered privately on the local setup page.

Connections are shown in the Mac sidebar after successful metadata-access checks.
Disconnect removes the connection and saved credentials, never the remote files.
Previously opened cached copies can remain until normal cache cleanup.

This build includes a daemon compiled from this fork. The CLI is retained from
pinned upstream `628114d17c1789bdcccabf1991c5f14793d921a4`. See the bundle and release
manifests for executable hashes and source revisions. Earlier 0.1.1 artifacts are
retained for rollback; they do not implement the new cloud connection format.

Validation evidence is maintained separately in the fork's release notes and
project status. Provider live tests must not be inferred from S3 protocol fixtures.
