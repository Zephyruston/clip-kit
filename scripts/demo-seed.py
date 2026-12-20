#!/usr/bin/env python3
"""Seed an isolated clip-kit data directory with synthetic demo content.

Only synthetic text and generated PNG images are written. The script refuses to
touch the real user data directory unless --force is given, and should normally
be pointed at an isolated XDG_DATA_HOME (for example under a cua-kit app
state directory).
"""
import argparse
import hashlib
import os
import shutil
import sqlite3
import struct
import sys
import time
import zlib


SCHEMA = """
CREATE TABLE IF NOT EXISTS items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('text','image')),
    hash BLOB NOT NULL UNIQUE,
    text TEXT NOT NULL DEFAULT '',
    image_path TEXT NOT NULL DEFAULT '',
    thumb_path TEXT NOT NULL DEFAULT '',
    width INTEGER NOT NULL DEFAULT 0,
    height INTEGER NOT NULL DEFAULT 0,
    size INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0,1))
);
CREATE INDEX IF NOT EXISTS idx_items_order
    ON items(pinned DESC, created_at DESC, id DESC);
PRAGMA user_version = 1;
"""


def make_png(width, height, seed):
    raw = bytearray()
    denom = max(1, height - 1)
    for y in range(height):
        t = y / denom
        r = (seed * 37 + int(140 * t)) % 256
        g = (seed * 53 + int(170 * (1.0 - t))) % 256
        b = (seed * 71 + 80) % 256
        raw.append(0)
        raw.extend(bytes((r, g, b)) * width)

    def chunk(tag, data):
        return (
            struct.pack(">I", len(data))
            + tag
            + data
            + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        )

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", zlib.compress(bytes(raw), 6))
        + chunk(b"IEND", b"")
    )


def real_data_homes():
    homes = {os.path.realpath(os.path.join(os.path.expanduser("~"), ".local", "share"))}
    env_home = os.environ.get("XDG_DATA_HOME")
    if env_home:
        homes.add(os.path.realpath(env_home))
    return homes


def safe_data_home(path):
    target = os.path.realpath(path)
    real_homes = real_data_homes()
    real_clip_dirs = {os.path.realpath(os.path.join(home, "clip-kit")) for home in real_homes}
    target_clip = os.path.realpath(os.path.join(target, "clip-kit"))
    if target in real_homes or target_clip in real_clip_dirs:
        print(
            "refusing to seed the real clip-kit data directory; pass an isolated --data-home",
            file=sys.stderr,
        )
        sys.exit(1)
    return target


def write_private_file(path, payload):
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL
    if hasattr(os, "O_NOFOLLOW"):
        flags |= os.O_NOFOLLOW
    fd = os.open(path, flags, 0o600)
    try:
        with os.fdopen(fd, "wb") as handle:
            fd = -1
            handle.write(payload)
    finally:
        if fd >= 0:
            os.close(fd)
    os.chmod(path, 0o600)


def private_chmod(path, mode):
    if os.path.exists(path):
        os.chmod(path, mode)


def seed(data_home, total_items, image_count, fresh, force):
    clip_dir = os.path.join(data_home, "clip-kit")
    images_dir = os.path.join(clip_dir, "images")
    if fresh and os.path.isdir(clip_dir):
        history = os.path.join(clip_dir, "history.db")
        if os.path.exists(history) and not force:
            print(
                "refusing to delete an existing clip-kit history database; pass --force",
                file=sys.stderr,
            )
            sys.exit(1)
        shutil.rmtree(clip_dir)
    if os.path.exists(clip_dir) and os.listdir(clip_dir):
        print(
            f"{clip_dir} already exists and is not empty; pass --fresh to regenerate",
            file=sys.stderr,
        )
        sys.exit(1)
    if total_items < 1:
        print("--items must be >= 1", file=sys.stderr)
        sys.exit(1)
    image_count = max(0, min(image_count, total_items))

    os.makedirs(images_dir, mode=0o700, exist_ok=True)
    private_chmod(clip_dir, 0o700)
    private_chmod(images_dir, 0o700)

    db_path = os.path.join(clip_dir, "history.db")
    fd = os.open(db_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    os.close(fd)
    private_chmod(db_path, 0o600)

    conn = sqlite3.connect(db_path)
    try:
        conn.executescript(SCHEMA)
        now_ms = int(time.time() * 1000)
        spacing_ms = 30_000
        text_count = total_items - image_count
        rows = []
        for index in range(text_count):
            if index == 0:
                text = "hello 中文 123"
            elif index == 1:
                text = "clip-kit 搜索过滤测试 · synthetic"
            elif index == 2:
                text = "第一行\n第二行\n第三行"
            elif index == 3:
                text = "https://example.com/clip-kit/demo?item=4"
            elif index == 4:
                text = "多行内容\n第二行 alpha\n第三行 beta"
            else:
                text = f"演示条目 {index:03d} · 合成文本记录 item-{index}"
            digest = hashlib.sha256(text.encode("utf-8")).digest()
            created_at = now_ms - (total_items - 1 - index) * spacing_ms
            rows.append(
                (
                    "text",
                    digest,
                    text,
                    "",
                    "",
                    0,
                    0,
                    len(text.encode("utf-8")),
                    created_at,
                    0,
                )
            )
        image_specs = [
            (800, 600),
            (640, 480),
            (1200, 800),
            (500, 500),
            (1024, 768),
            (960, 540),
        ]
        for image_index in range(image_count):
            width, height = image_specs[image_index % len(image_specs)]
            original = make_png(width, height, image_index + 1)
            digest = hashlib.sha256(original).digest()
            hex_hash = digest.hex()
            image_rel = f"images/{hex_hash}.png"
            thumb_rel = f"images/{hex_hash}.thumb.png"

            max_dim = 320
            scale = min(1.0, max_dim / max(width, height))
            thumb_w = max(1, int(round(width * scale)))
            thumb_h = max(1, int(round(height * scale)))
            thumbnail = make_png(thumb_w, thumb_h, image_index + 11)

            for rel, payload in ((image_rel, original), (thumb_rel, thumbnail)):
                file_path = os.path.join(clip_dir, rel)
                write_private_file(file_path, payload)

            created_at = now_ms - (image_count - 1 - image_index) * spacing_ms
            rows.append(
                (
                    "image",
                    digest,
                    "",
                    image_rel,
                    thumb_rel,
                    width,
                    height,
                    len(original),
                    created_at,
                    0,
                )
            )

        conn.executemany(
            """INSERT INTO items(kind, hash, text, image_path, thumb_path, width, height, size, created_at, pinned)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)""",
            rows,
        )
        conn.commit()
        conn.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    finally:
        conn.close()

    for name in ("history.db", "history.db-wal", "history.db-shm"):
        private_chmod(os.path.join(clip_dir, name), 0o600)
    private_chmod(clip_dir, 0o700)
    private_chmod(images_dir, 0o700)
    print(
        f"seeded {total_items} synthetic items ({image_count} images) into {clip_dir}"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--data-home",
        required=True,
        help="isolated XDG_DATA_HOME directory (clip-kit data goes in <data-home>/clip-kit)",
    )
    parser.add_argument("--items", type=int, default=500, help="total synthetic items")
    parser.add_argument("--images", type=int, default=4, help="number of image items")
    parser.add_argument(
        "--fresh",
        action="store_true",
        help="remove an existing <data-home>/clip-kit directory first",
    )
    parser.add_argument(
        "--force",
        action="store_true",
        help="allow pointing at the real ~/.local/share directory (not recommended)",
    )
    args = parser.parse_args()
    data_home = os.path.abspath(args.data_home)
    if not args.force:
        data_home = safe_data_home(data_home)
    os.umask(0o077)
    os.makedirs(data_home, mode=0o700, exist_ok=True)
    seed(data_home, args.items, args.images, args.fresh, args.force)


if __name__ == "__main__":
    main()