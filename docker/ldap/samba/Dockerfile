# Samba Active Directory domain controller for docker/ldap/compose.yml.
FROM debian:trixie-slim
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      samba samba-ad-dc samba-ad-provision winbind krb5-user ldb-tools openssl \
 && rm -rf /var/lib/apt/lists/*
COPY entrypoint.sh /usr/local/bin/molcajete-samba
ENTRYPOINT ["/bin/sh", "/usr/local/bin/molcajete-samba"]
