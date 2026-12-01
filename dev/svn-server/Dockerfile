# Local Subversion server for development and manual testing only.
# Serves the same repositories two ways:
#   svn://localhost:3690/demo        (svnserve)
#   https://127.0.0.1:8443/svn/demo  (Apache + mod_dav_svn, self-signed certificate)
FROM alpine:3

RUN apk add --no-cache subversion apache2 apache2-ssl apache2-webdav apache2-utils mod_dav_svn openssl su-exec

# Self-signed certificate, so clients see an "issuer is not trusted" failure
# like with a typical internal company server.
RUN openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
      -subj "/CN=localhost/O=svn-client dev" \
      -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" \
      -keyout /etc/ssl/apache2/server.key -out /etc/ssl/apache2/server.pem

COPY svnserve.conf passwd authz /etc/svn/
COPY apache-svn.conf /etc/apache2/conf.d/svn.conf
COPY entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod +x /usr/local/bin/entrypoint.sh

VOLUME /srv/svn
EXPOSE 3690 443

ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
