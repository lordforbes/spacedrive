# Direct cloud connections: implementation and release gates

The owner requested NAS, Google Drive, OneDrive, Cloudflare R2 and S3-compatible
storage, with Digital Assistant owning the OAuth registrations. Branch
`feature/direct-cloud-connections` follows the installed `da-mac-v0.1.1`.
The 0.2.0 candidate is not yet installed or published.

## Implemented

- **Cloud connections…** opens a private, 15-minute loopback setup page with
  Google/OneDrive sign-in, an R2 preset, generic S3 configuration and disconnect.
  Capability URLs, Host/Origin checks, CSP, no-store and no-referrer headers
  protect the setup page. PKCE and single-use, time-bounded state protect OAuth.
- Google requests `drive.readonly`; Microsoft requests delegated `Files.Read`
  and `offline_access`. No write scope or Microsoft confidential-client secret
  is used. Tokens stay daemon-side in the existing encrypted credential store.
  Refresh is serialized and rotated refresh tokens persist before use.
- Connections use independent UUIDs, separate from bucket/root identity. Same
  bucket names on different endpoints and connections in different libraries
  cannot overwrite each other's credentials. Selected-library ownership and
  tracking are checked for listing and opening.
- Direct REST adapters browse Google My Drive, Shared with me and Shared drives,
  and the user's OneDrive. Opaque provider IDs preserve duplicate filenames;
  OneDrive remote items retain their drive and item identifiers. Standalone
  SharePoint site discovery is outside this milestone.
- Listing fetches immediate-child metadata only. It does not recurse, sync,
  index or request object contents/thumbnails. Provider paging is followed with
  bounds and loop detection before existing client sorting/cursor paging.
  Very large folders still need performance work; no large-account claim is made.
- Explicit opening streams only the selected file into a private cache, capped
  at 512 MiB per file and 2 GiB total. Older copies are pruned as needed or after
  seven days during a later open. Completed copies are read-only. Google-native
  documents use an allowlisted provider viewer. No cloud editing sync is offered.
- All direct backends reject writes, deletion and directory creation. No cloud
  rename, upload, whole-account search or Quick Preview is added. Existing
  local/mounted-source operations and indexed search retain their behavior.
- Disconnect untracks the connection and removes saved credentials, never remote
  files. Cached copies already opened are subject to normal cache cleanup.
- New wire operations are `action:cloud.setup.input` and `query:cloud.open`;
  registration macros and native mirrors are used. TypeScript is regenerated
  from backend types. No existing wire operation is reshaped.

NAS uses Finder's SMB/NFS mount and the existing folder picker. macOS owns the
NAS login. Mounting a share provides remote access without syncing its contents.
The native controls intentionally extend this independent fork's storage scope;
this is not a claim of complete upstream React UI parity.

## Registration state

Google's existing Desktop client **SpaceDrive** belongs to DA's project
`premium-apex-517622-v5`. The owner authorized adding a secret; the old secret
and unrelated project clients remain unchanged. Its private JSON is stored
outside the repository under application support with mode 0600. Drive API
is still disabled pending explicit acceptance of the terms shown on its console
enable page. Only the no-charge Standard Tier is authorized for consideration;
no billing account or paid Scaled Tier is to be added.

Microsoft **Spacedrive DA Preview** is a public native client in the DA tenant,
with business/personal audience and callback
`http://localhost/oauth/microsoft/callback`. No secret or tenant-wide file
consent was created. Dynamic delegated consent is requested per account.
Administrator sign-in is complete for both services; account-level app consent
and live browsing remain to be verified. Provider testing, restricted-scope and
unverified-publisher policies may limit other users until separately addressed.

R2 uses `https://<ACCOUNT_ID>.r2.cloudflarestorage.com`, region `auto`, and
bucket-scoped Object Read only keys. Other S3 services require their endpoint,
region, bucket and read-only keys. Keys are entered privately in the setup page.
No actual provider credentials have been requested through chat.

## Verification and release gates

Passed so far: 188 native tests (three pre-existing ignored), 26 wire-contract
tests and 19 core cloud tests (one live S3 check ignored). Refresh testing uses a
local token service and verifies serialized refresh, persisted rotation and
read-only scopes. Metadata fixtures cover duplicate names, stable identities,
Unicode/slashes, cursor pages and zero object GETs during S3 listing.

The three final direct-backend tests and full setup/server/library integration
passed, including separate restored accounts, OAuth cancellation/state checks,
foreign-origin rejection, library isolation, zero object downloads while browsing
and selected-file-only downloading. Local-source regression acceptance also
passed. TypeScript regeneration, formatting and native lint passed. License
notices include a version-pinned upstream MIT supplement for the new OAuth
dependency. Final core lint passed. Remaining checks are optimized daemon packaging,
signature/provenance verification and installed-app acceptance. The integration uses local S3 fixtures and cannot certify live
Google/Microsoft/R2/third-party S3 accounts. Live OAuth consent and provider
access must be recorded separately when authorized and available.

Packaging now accepts a daemon built from this fork; only the CLI remains from
pinned upstream `628114d17c1789bdcccabf1991c5f14793d921a4`. Private client config
and tokens must never enter the bundle, source history or public artifacts.
The earlier 0.1.1 archive and installed app remain the rollback baseline until
0.2.0 verification completes.

## Sources checked

- [Google desktop OAuth](https://developers.google.com/identity/protocols/oauth2/native-app)
- [Google Drive scopes](https://developers.google.com/workspace/drive/api/guides/api-specific-auth)
- [Google restricted scope verification](https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification)
- [Microsoft app registration](https://learn.microsoft.com/en-us/graph/auth-register-app-v2)
- [Microsoft account audiences](https://learn.microsoft.com/en-us/entra/identity-platform/v2-supported-account-types)
- [Microsoft redirect URI rules](https://learn.microsoft.com/en-us/entra/identity-platform/reply-url)
- [Cloudflare R2 S3 setup](https://developers.cloudflare.com/r2/get-started/s3/)
- [Cloudflare R2 token permissions](https://developers.cloudflare.com/r2/api/tokens/)
