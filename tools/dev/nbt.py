"""Minimal typed NBT reader/writer helpers for tooling.

read(bytes) -> python values wrapped with their tag type: (type, value)
snbt(tagged) -> SNBT text with type suffixes.
"""
import gzip
import io
import struct


def read(data):
    if data[:2] == b"\x1f\x8b":
        data = gzip.decompress(data)
    f = io.BytesIO(data)
    b = f.read

    def s():
        n = struct.unpack(">H", b(2))[0]
        return b(n).decode("utf8", "replace")

    def p(t):
        if t == 1: return (t, struct.unpack(">b", b(1))[0])
        if t == 2: return (t, struct.unpack(">h", b(2))[0])
        if t == 3: return (t, struct.unpack(">i", b(4))[0])
        if t == 4: return (t, struct.unpack(">q", b(8))[0])
        if t == 5: return (t, struct.unpack(">f", b(4))[0])
        if t == 6: return (t, struct.unpack(">d", b(8))[0])
        if t == 7:
            n = struct.unpack(">i", b(4))[0]
            return (t, list(struct.unpack(">%db" % n, b(n))))
        if t == 8: return (t, s())
        if t == 9:
            e = b(1)[0]
            n = struct.unpack(">i", b(4))[0]
            return (t, [p(e) for _ in range(n)])
        if t == 10:
            d = {}
            while True:
                e = b(1)[0]
                if e == 0:
                    return (t, d)
                k = s()
                d[k] = p(e)
        if t == 11:
            n = struct.unpack(">i", b(4))[0]
            return (t, list(struct.unpack(">%di" % n, b(4 * n))))
        if t == 12:
            n = struct.unpack(">i", b(4))[0]
            return (t, list(struct.unpack(">%dq" % n, b(8 * n))))
        raise ValueError(t)

    t = b(1)[0]
    s()
    return p(t)


def plain(v):
    t, x = v
    if t == 10:
        return {k: plain(y) for k, y in x.items()}
    if t == 9:
        return [plain(y) for y in x]
    return x


def quote(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n") + '"'


def snbt(v):
    t, x = v
    if t == 1: return "%db" % x
    if t == 2: return "%ds" % x
    if t == 3: return "%d" % x
    if t == 4: return "%dL" % x
    if t == 5: return "%rf" % struct.unpack(">f", struct.pack(">f", x))[0]
    if t == 6: return "%rd" % x
    if t == 7: return "[B;" + ",".join("%db" % i for i in x) + "]"
    if t == 8: return quote(x)
    if t == 9: return "[" + ",".join(snbt(i) for i in x) + "]"
    if t == 10:
        ok = lambda k: k and all(c.isalnum() or c in "_-.+" for c in k)
        return "{" + ",".join((k if ok(k) else quote(k)) + ":" + snbt(i) for k, i in x.items()) + "}"
    if t == 11: return "[I;" + ",".join(str(i) for i in x) + "]"
    if t == 12: return "[L;" + ",".join("%dL" % i for i in x) + "]"
