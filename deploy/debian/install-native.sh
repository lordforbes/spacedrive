#!/usr/bin/env bash
set -euo pipefail
if [ "$(id -u)" != 0 ]; then echo 'Run this installer as root.' >&2; exit 1; fi
if [ "$(uname -m)" != x86_64 ]; then echo 'This package is for Debian x86-64.' >&2; exit 1; fi
archive=${1:?Usage: install-native.sh /path/to/spacedrive-da-debian-amd64.tar.gz}
archive=$(realpath "$archive")
stage=$(mktemp -d /tmp/spacedrive-da-install.XXXXXX)
trap 'rm -rf "$stage"' EXIT
if tar -tzf "$archive" | grep -E '(^/|(^|/)\.\.(/|$))' >/dev/null; then echo 'Invalid archive paths.' >&2; exit 1; fi
tar -xzf "$archive" -C "$stage" --no-same-owner --no-same-permissions
(cd "$stage" && sha256sum -c SHA256SUMS)
test -s "$stage/source-revision.txt"
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends ca-certificates libssl3t64 libfontconfig1 curl
if ! id spacedrive-da >/dev/null 2>&1; then useradd --system --home-dir /var/lib/spacedrive-da --shell /usr/sbin/nologin --user-group spacedrive-da; fi
install -d -m 700 -o spacedrive-da -g spacedrive-da /var/lib/spacedrive-da
install -d -m 700 /etc/spacedrive-da /var/backups/spacedrive-da
install -d -m 755 /opt/spacedrive-da/bin /opt/spacedrive-da/notices
if systemctl is-active --quiet spacedrive-da; then systemctl stop spacedrive-da; fi
if [ -f /opt/spacedrive-da/bin/sd-server ]; then
 backup=/var/backups/spacedrive-da/$(date -u +%Y%m%dT%H%M%SZ)
 install -d -m 700 "$backup"
 cp -a /opt/spacedrive-da/bin/sd-server "$backup/"
 tar -czf "$backup/private-data.tar.gz" -C /var/lib/spacedrive-da .
 if [ -f /etc/spacedrive-da/server.env ]; then cp -a /etc/spacedrive-da/server.env "$backup/"; fi
fi
install -m 755 "$stage/sd-server" /opt/spacedrive-da/bin/sd-server
cp -a "$stage/notices/." /opt/spacedrive-da/notices/
install -m 644 "$stage/source-revision.txt" /opt/spacedrive-da/source-revision.txt
install -m 644 "$stage/spacedrive-da.service" /etc/systemd/system/spacedrive-da.service
if [ ! -f /etc/spacedrive-da/server.env ]; then
 (umask 077; printf 'SD_AUTH=owner:%s\nDATA_DIR=/var/lib/spacedrive-da\nSD_PUBLIC_URL=\nRUST_LOG=info\n' "$(openssl rand -hex 24)" > /etc/spacedrive-da/server.env)
fi
chmod 600 /etc/spacedrive-da/server.env
systemctl daemon-reload
systemctl enable --now spacedrive-da
printf '%s\n' 'Installed Spacedrive DA. Owner login is stored privately in /etc/spacedrive-da/server.env.'
printf '%s\n' 'Service binds 127.0.0.1:8080; no tunnel, firewall or LAN configuration was changed.'
