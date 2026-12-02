#!/bin/sh
# Provisions the EXAMPLE.TEST domain once, with test users and groups
# (one nested); makes a CA and a certificate for localhost and
# dc1.example.test in /certs (Samba's own has no subjectAltName), and runs
# the domain controller in the foreground.
set -eu
if [ ! -f /var/lib/samba/private/sam.ldb ]; then
  rm -f /etc/samba/smb.conf
  samba-tool domain provision --realm=EXAMPLE.TEST --domain=EXAMPLE \
    --server-role=dc --dns-backend=SAMBA_INTERNAL --use-rfc2307 \
    --adminpass='Admin-password1' --host-name=dc1
  samba-tool domain passwordsettings set --complexity=off --min-pwd-length=8
  samba-tool user create molcajete 'search-password'
  samba-tool user create alice 'alice-password'
  samba-tool user create bob 'bob-password'
  samba-tool user create dave 'dave-password'
  samba-tool user disable dave
  samba-tool group add molcajete-admins
  samba-tool group add staff
  samba-tool group add ops
  samba-tool group addmembers molcajete-admins alice
  samba-tool group addmembers staff alice,bob,ops
  samba-tool group addmembers ops bob
fi
mkdir -p /certs /var/lib/samba/private/molcajete-tls
tls=/var/lib/samba/private/molcajete-tls
if [ ! -f $tls/server.pem ]; then
  openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=molcajete test AD CA" \
    -keyout $tls/ca.key -out $tls/ca.pem 2>/dev/null
  openssl req -newkey rsa:2048 -nodes -subj "/CN=dc1.example.test" \
    -keyout $tls/server.key -out $tls/server.csr 2>/dev/null
  printf 'subjectAltName=DNS:localhost,DNS:dc1.example.test,IP:127.0.0.1\n' > $tls/ext.cnf
  openssl x509 -req -in $tls/server.csr -CA $tls/ca.pem -CAkey $tls/ca.key \
    -CAcreateserial -days 3650 -extfile $tls/ext.cnf -out $tls/server.pem 2>/dev/null
  chmod 600 $tls/server.key
fi
if ! grep -q 'tls certfile' /etc/samba/smb.conf; then
  sed -i "/^\[global\]/a\\
\ttls enabled = yes\\
\ttls keyfile = $tls/server.key\\
\ttls certfile = $tls/server.pem\\
\ttls cafile = $tls/ca.pem" /etc/samba/smb.conf
fi
cp $tls/ca.pem /certs/ca.pem
chmod 644 /certs/ca.pem
exec samba -F --debug-stdout
