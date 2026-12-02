# OpenLDAP test directory for docker/ldap/compose.yml.
FROM alpine:3.22
RUN apk add --no-cache openldap openldap-back-mdb openldap-clients openldap-overlay-all openssl
COPY slapd.conf seed.ldif entrypoint.sh /etc/openldap/molcajete/
ENTRYPOINT ["/bin/sh", "/etc/openldap/molcajete/entrypoint.sh"]
