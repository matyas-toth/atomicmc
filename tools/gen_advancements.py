"""Advancements of the vanilla datapack in one table, with their places in the advancement screen
(`TreeNodePosition`).

Rows are sorted by id: [id, parent row or null, criteria [[name, trigger, conditions]], requirements
(indices of criteria), display or null, rewards].
"""
import json
import os


class Node:
    """`TreeNodePosition`"""

    def __init__(self, row, kids, parent, prev, index, x):
        self.row, self.parent, self.prev, self.index, self.x = row, parent, prev, index, x
        self.children, self.ancestor, self.thread = [], self, None
        self.y, self.mod, self.change, self.shift = -1.0, 0.0, 0.0, 0.0
        last = None
        for k in kids.get(row, []):
            last = Node(k, kids, self, last, len(self.children) + 1, x + 1)
            self.children.append(last)

    def first(self):
        if not self.children:
            self.y = self.prev.y + 1 if self.prev else 0.0
            return
        n = None
        for c in self.children:
            c.first()
            n = c.apportion(n or c)
        f = f1 = 0.0
        for c in reversed(self.children):
            c.y += f
            c.mod += f
            f1 += c.change
            f += c.shift + f1
        mid = (self.children[0].y + self.children[-1].y) / 2
        if self.prev:
            self.y = self.prev.y + 1
            self.mod = self.y - mid
        else:
            self.y = mid

    def second(self, off, x, top):
        self.y += off
        self.x = x
        top = min(top, self.y)
        for c in self.children:
            top = c.second(off + self.mod, x + 1, top)
        return top

    def third(self, d):
        self.y += d
        for c in self.children:
            c.third(d)

    def left(self):
        return self.thread or (self.children[0] if self.children else None)

    def right(self):
        return self.thread or (self.children[-1] if self.children else None)

    def apportion(self, node):
        if not self.prev:
            return node
        a, b, c, d = self, self, self.prev, self.parent.children[0]
        f, f1, f2, f3 = self.mod, self.mod, c.mod, d.mod
        while c.right() and a.left():
            c, a, d, b = c.right(), a.left(), d.left(), b.right()
            b.ancestor = self
            gap = c.y + f2 - (a.y + f) + 1
            if gap > 0:
                (c.ancestor if c.ancestor in self.parent.children else node).move(self, gap)
                f += gap
                f1 += gap
            f2 += c.mod
            f += a.mod
            f3 += d.mod
            f1 += b.mod
        if c.right() and not b.right():
            b.thread = c.right()
            b.mod += f2 - f1
        else:
            if a.left() and not d.left():
                d.thread = a.left()
                d.mod += f - f3
            node = self
        return node

    def move(self, node, shift):
        n = node.index - self.index
        if n:
            node.change -= shift / n
            self.change += shift / n
        node.shift += shift
        node.y += shift
        node.mod += shift

    def places(self, out):
        out[self.row] = (self.x, self.y)
        for c in self.children:
            c.places(out)


def table(data, strip):
    root = os.path.join(data, "advancement")
    found = {}
    for d, _, fs in os.walk(root):
        for f in fs:
            p = os.path.relpath(os.path.join(d, f), root).replace(os.sep, "/")[:-5]
            with open(os.path.join(d, f), encoding="utf8") as h:
                raw = json.load(h)
                found[p] = strip(raw)
                # Names of criteria are no ids, even where they look like one.
                found[p]["criteria"] = {c: strip(v) for c, v in raw["criteria"].items()}
                found[p]["requirements"] = raw.get("requirements")
    ids = sorted(found)
    row = {n: i for i, n in enumerate(ids)}
    kids = {}
    for n in ids:
        if "parent" in found[n]:
            kids.setdefault(row[found[n]["parent"]], []).append(row[n])
    at = {}
    for n in ids:
        if "parent" not in found[n] and "display" in found[n]:
            t = Node(row[n], kids, None, None, 1, 0)
            t.first()
            top = t.second(0.0, 0, t.y)
            if top < 0:
                t.third(-top)
            t.places(at)
    out = []
    for n in ids:
        a = found[n]
        names = list(a["criteria"])
        needs = a.get("requirements") or [[c] for c in names]
        show = a.get("display")
        if show:
            show["x"], show["y"] = at[row[n]]
        out.append([n, row[a["parent"]] if "parent" in a else None, [[c, v["trigger"], v.get("conditions")] for c, v in a["criteria"].items()],
                    [[names.index(c) for c in g] for g in needs], show, a.get("rewards"), a.get("sends_telemetry_event", False)])
    return out
