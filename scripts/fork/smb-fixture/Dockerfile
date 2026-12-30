# Disposable SMB2/3 NAS fixture. Bind its port to loopback only.
FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
RUN apt-get update && apt-get install -y --no-install-recommends samba smbclient && rm -rf /var/lib/apt/lists/*
COPY smb.conf /etc/samba/smb.conf
RUN useradd -M -s /usr/sbin/nologin datest && mkdir -p /share && chown datest:datest /share && chmod 700 /share
EXPOSE 445
CMD ["/usr/sbin/smbd", "--foreground", "--no-process-group", "--debug-stdout"]
