#!/usr/bin/env python3
"""Writes an svn dump with many revisions, for testing history performance.

    python3 dev/svn-server/make-big-repo.py 10000 \
      | docker exec -i svn-client-dev-svn sh -c 'svnadmin create /srv/svn/big && svnadmin load -q /srv/svn/big'
    docker restart svn-client-dev-svn   # applies ownership and the shared svnserve config

Result: svn://localhost/big/trunk with trunk/branches/tags and N commits that
add or change files under trunk/src. Every 500th message is Korean, for search.
"""
import sys
import uuid
from datetime import datetime, timedelta, timezone

AUTHORS = ["dev", "kim", "lee", "park"]
FILES = 200


def props(items):
    body = "".join(f"K {len(k.encode())}\n{k}\nV {len(v.encode())}\n{v}\n" for k, v in items) + "PROPS-END\n"
    return body.encode()


def write_revision(out, rev, items, nodes):
    p = props(items)
    out.write(f"Revision-number: {rev}\nProp-content-length: {len(p)}\nContent-length: {len(p)}\n\n".encode())
    out.write(p + b"\n")
    for node in nodes:
        out.write(node)


def dir_node(path):
    p = props([])
    return f"Node-path: {path}\nNode-kind: dir\nNode-action: add\nProp-content-length: {len(p)}\nContent-length: {len(p)}\n\n".encode() + p + b"\n\n"


def file_node(path, action, text):
    data = text.encode()
    header = f"Node-path: {path}\nNode-kind: file\nNode-action: {action}\nText-content-length: {len(data)}\nContent-length: {len(data)}\n\n"
    return header.encode() + data + b"\n\n"


def main():
    count = int(sys.argv[1]) if len(sys.argv) > 1 else 10000
    out = sys.stdout.buffer
    start = datetime(2024, 1, 1, tzinfo=timezone.utc)
    stamp = lambda i: (start + timedelta(minutes=17 * i)).strftime("%Y-%m-%dT%H:%M:%S.000000Z")

    out.write(f"SVN-fs-dump-format-version: 2\n\nUUID: {uuid.uuid4()}\n\n".encode())
    write_revision(out, 0, [("svn:date", stamp(0))], [])
    write_revision(
        out, 1,
        [("svn:author", "dev"), ("svn:date", stamp(1)), ("svn:log", "Create standard layout")],
        [dir_node("trunk"), dir_node("branches"), dir_node("tags"), dir_node("trunk/src")],
    )
    contents = {}
    for rev in range(2, count + 2):
        n = rev - 2
        path = f"trunk/src/module-{n % FILES:03d}.txt"
        action = "change" if path in contents else "add"
        contents[path] = contents.get(path, "") + f"line {n}\n"
        if n % 500 == 0:
            msg = f"릴리스 준비 #{n // 500}: 설정 정리\n\n본문 두 번째 줄"
        else:
            msg = f"Update module {n % FILES} (change {n})"
        write_revision(
            out, rev,
            [("svn:author", AUTHORS[n % len(AUTHORS)]), ("svn:date", stamp(rev)), ("svn:log", msg)],
            [file_node(path, action, contents[path])],
        )


if __name__ == "__main__":
    main()
