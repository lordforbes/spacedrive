# Spacedrive DA browser server on Debian

This fork runs storage, its catalog, cloud credentials and selected-file cache on
the Debian server. Clients use a browser. The Mac native preview is not required
for this deployment. This is an independent preview, not an official release.

The deployment target is Debian 13 x86-64. Host addresses and SSH credentials
are kept in private deployment inventory outside this repository. Private keys,
passwords and host-specific environment files never belong in source.

## Storage and account behavior

- Local folders and NAS shares are on Debian. Mount SMB/NFS shares on Debian,
  then add their server paths in Storage. A browser cannot use Finder's mounts.
- Google Drive, OneDrive, R2 and S3 use the same read-only backend as the Mac
  preview. Listings fetch metadata; they do not sync accounts or download files.
- **Cloud connections…** opens an authenticated server setup tab. The browser
  never receives saved OAuth tokens or client secrets. The internal daemon
  setup listener remains loopback-only.
- Opening a cloud file prepares only that selected file. The browser polls a
  short-lived ticket while it is prepared, avoiding one long HTTP request
  through a tunnel. The server then supplies an authenticated, expiring download
  link, or Google's viewer for Google-native documents.
- Selected-file cache limits remain 512 MiB per file, 2 GiB total, with old files
  pruned as needed or after seven days during a later open. No editing sync,
  cloud upload, cloud delete or cloud whole-account index is introduced.
- Physical disk discovery keeps cloud adapters in memory. Real NAS unmounts
  continue to remove their live mount entries normally.

## First deployment

The service is intended for one trusted owner/administrator. Existing server
RPC is administrative; multiple Basic-auth names do not create isolated users
or separate permissions. Keep the service on loopback behind the owner's tunnel
or another authenticated, encrypted access path.

The target LXC has 2 vCPUs, 2 GiB RAM, 1 GiB swap and a 40 GiB root disk. Build
artifacts outside that container; runtime capacity and large-index behavior must
be measured separately. No Proxmox, LAN, VPN, ZeroTier or tunnel settings are
changed by this deployment.

For Docker on a suitable build host:

```sh
cp deploy/debian/.env.example deploy/debian/.env
chmod 600 deploy/debian/.env
# Edit SD_AUTH to a unique owner:password. Do not use a shared/default password.
# Set SD_PUBLIC_URL once the tunnel HTTPS hostname is known.
docker compose --env-file deploy/debian/.env -f deploy/debian/compose.yaml build
docker compose --env-file deploy/debian/.env -f deploy/debian/compose.yaml up -d
```

The image is based on Debian, runs as a dedicated unprivileged user, uses a
read-only root filesystem and a persistent `/data` volume, and publishes only
loopback port 8080 by default. P2P and automatic indexing of service-account
folders are off. Add selected NAS/local mounts read-only in Compose. No Docker
engine is required on the target when using the native systemd package instead.

For a native package, the same `sd-server` binary includes the browser UI. Use a
dedicated service account, a private persistent data directory and a root-only
EnvironmentFile containing `SD_AUTH`, `DATA_DIR` and the optional `SD_PUBLIC_URL`.
The provided systemd template binds loopback and does not index default folders.
A Cloudflare Tunnel connector on this server can target `http://127.0.0.1:8080`.

## Web OAuth registrations

The final Cloudflare Tunnel hostname is needed before live web sign-in can be
configured. Set `SD_PUBLIC_URL=https://your-chosen-hostname` on the server. This
value is trusted administrator configuration, never taken from a request's Host
or forwarded headers. Non-loopback HTTP is rejected for cloud setup; HTTP
localhost is allowed for isolated development tests.

Register web clients under the DA-owned Google project and Microsoft tenant:

- Google web callback: `https://your-chosen-hostname/oauth/google/callback`.
  Requested scope remains `https://www.googleapis.com/auth/drive.readonly`.
- Microsoft web callback: `https://your-chosen-hostname/oauth/microsoft/callback`.
  Delegated scopes remain `Files.Read offline_access`. No organisation-wide
  consent is needed for the owner's connection.
- Both server web clients need confidential-client secrets. Do not distribute
  them in images, downloads, Git or the browser. Store separate mode-0600 files
  in `$DATA_DIR/cloud-client-config/google.json` and `microsoft.json`, each using
  `{"web":{"client_id":"...","client_secret":"..."}}`.
- Existing native desktop configurations are not silently reused as web clients.
  Google currently shows the existing project's MailCraft consent branding;
  changing that branding would affect its other clients and needs a separate
  owner decision. The old Mac Google grant remains unsubmitted.
- R2/S3 credentials are entered privately through the authenticated HTTPS setup
  page. Use bucket-scoped read-only keys; no global Cloudflare API key is needed.

Google Drive API was enabled in the owner's existing project after explicit
approval; the console showed **Current tier: Standard**. No Scaled Tier or
billing account was added.

Back up the complete private data directory, including its key material, before
upgrades. Keep those backups private. An image or binary backup alone cannot
restore saved account credentials and the catalog.

## Verification state

The Mac 0.2.1 backend has browsed the live OneDrive account through periodic
physical refresh, including cursor paging and child folders with zero object
fetches. Debian x86-64 CI passed four gateway tests, four cloud integration
checks and 26 wire checks. The native package from `0f3df6f` is installed on the
owner's Debian target. Authentication, unauthenticated rejection, embedded UI,
restart persistence, private permissions, web OAuth callbacks/PKCE/cancellation,
and disposable S3 metadata/ticket/download/range acceptance passed there.
Idle memory after these checks was about 35 MiB; large-index capacity remains
unmeasured. The Cloudflare Tunnel connection and real web-account consent are
still pending. An installed preview is not evidence of live provider sign-in.
