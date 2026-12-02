#!/bin/sh
# Makes a CA and a certificate for localhost in /certs (once), loads the
# seed entries into an empty database, and runs slapd on ldap:// and
# ldaps://.
set -eu
mkdir -p /certs /run/openldap /var/lib/openldap/data
if [ ! -f /certs/server.pem ]; then
  openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=molcajete test LDAP CA" \
    -keyout /certs/ca.key -out /certs/ca.pem 2>/dev/null
  openssl req -newkey rsa:2048 -nodes -subj "/CN=localhost" \
    -keyout /certs/server.key -out /certs/server.csr 2>/dev/null
  printf 'subjectAltName=DNS:localhost,IP:127.0.0.1\n' > /certs/ext.cnf
  openssl x509 -req -in /certs/server.csr -CA /certs/ca.pem -CAkey /certs/ca.key \
    -CAcreateserial -days 3650 -extfile /certs/ext.cnf -out /certs/server.pem 2>/dev/null
  chmod 644 /certs/*.pem /certs/server.key
fi
if [ ! -f /var/lib/openldap/data/data.mdb ]; then
  slapadd -f /etc/openldap/molcajete/slapd.conf -l /etc/openldap/molcajete/seed.ldif
fi
exec slapd -f /etc/openldap/molcajete/slapd.conf -h "ldap:/// ldaps:///" -d 256
