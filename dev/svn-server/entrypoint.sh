#!/bin/sh
# Creates the demo repository (trunk/branches/tags) on first start, then serves
# every repository under /srv/svn over svn:// (svnserve) and https:// (Apache).
# Both servers run as the `apache` user so they can share the repositories.
set -eu

REPO=/srv/svn/demo
if [ ! -d "$REPO" ]; then
  svnadmin create "$REPO"
  svn mkdir -q -m "Create standard layout" \
    "file://$REPO/trunk" "file://$REPO/branches" "file://$REPO/tags"
  echo "created $REPO"
fi
# All repositories share one svnserve config, kept in /etc/svn.
for conf in /srv/svn/*/conf; do
  ln -sf /etc/svn/svnserve.conf "$conf/svnserve.conf"
done
chown -R apache:apache /srv/svn

# Apache basic-auth file from the same test accounts svnserve uses.
: > /etc/svn/htpasswd
sed -n 's/^\([^#[][^ =]*\) *= *\(.*\)$/\1 \2/p' /etc/svn/passwd | while read -r user pass; do
  htpasswd -bB /etc/svn/htpasswd "$user" "$pass"
done

su-exec apache svnserve --daemon --root /srv/svn --listen-port 3690
exec httpd -DFOREGROUND
