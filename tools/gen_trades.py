"""Read the trades of villagers and wandering traders out of the decompiled `VillagerTrades`.

`trades()` gives `{profession: {level: [offer, ...]}, "wandering_trader": [[offers, amount], ...]}`; an offer is the
name of its `ItemListing` class followed by the constructor's arguments, ids without a namespace."""

import os
import re

SRC = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".research", "mojmap-src", "net", "minecraft", "world", "entity", "npc",
                   "VillagerTrades.java")
TOKEN = re.compile(r'\s*("(?:[^"\\]|\\.)*"|-?\d+(?:\.\d+)?F?|[A-Za-z_][\w.]*|->|\[\]|[(){},;<>\[\]])')


class Parser:
    def __init__(self, text):
        self.t = TOKEN.findall(text)
        self.i = 0

    def peek(self):
        return self.t[self.i]

    def take(self, want=None):
        x = self.t[self.i]
        assert want is None or x == want, (want, self.t[self.i - 5 : self.i + 5])
        self.i += 1
        return x

    def args(self, close):
        out = []
        while self.peek() != close:
            out.append(self.expr())
            if self.peek() == ",":
                self.take()
        self.take(close)
        return out

    def expr(self):
        x = self.take()
        if x == "new":
            x = self.take()
        if x.startswith('"'):
            v = x[1:-1]
        elif re.match(r"-?\d", x):
            v = float(x[:-1]) if x.endswith("F") else int(x)
        else:
            v = x
        while True:
            p = self.peek()
            if p == "[]":  # new T[]{...}
                self.take()
                self.take("{")
                v = self.args("}")
            elif p == "(":
                self.take()
                v = [v.split(".")[-1], *self.args(")")]
            elif p.startswith(".") if p else False:
                break
            else:
                break
        return v


def plain(v):
    """`Items.WHEAT` → `wheat`."""
    if isinstance(v, list):
        if v and v[0] in ("potionCost", "potion"):
            return {"potionCost": "water_potion", "potion": "potion:"}[v[0]] + (plain(v[1]) if v[0] == "potion" else "")
        return [plain(x) for x in v]
    if isinstance(v, str) and re.match(r"(Items|Blocks|MobEffects|Potions|StructureTags|MapDecorationTypes|VillagerType|EnchantmentTags)\.", v):
        return v.split(".")[-1].lower()
    return v


def chained(text, head):
    """Split `builder().put(...).put(...)` into calls."""
    return text


def trades():
    s = open(SRC, encoding="utf8").read()
    normal = s[s.index("TRADES = net.minecraft.Util.make(") : s.index("WANDERING_TRADER_TRADES = ")]
    out = {}
    for m in re.finditer(r"map\.put\(\s*VillagerProfession\.(\w+),", normal):
        body = normal[m.end() :]
        end = re.search(r"\n         \);", body).start()
        body = body[:end]
        levels = {}
        # Either ImmutableMap.of(1, new ItemListing[]{...}, 2, ...) or a builder with put(1, ...)
        for l in re.finditer(r"(?<![\w.])([1-5]),\s*new VillagerTrades\.ItemListing\[\]\{", body):
            text = body[l.end() - 1 :]
            depth = 0
            for k, c in enumerate(text):
                depth += (c == "{") - (c == "}")
                if depth == 0:
                    break
            text = re.sub(r"ImmutableMap\.builder\(\)((?:\s*\.put\([^()]*\))+)\s*\.build\(\)",
                          lambda b: "types(" + ", ".join(re.findall(r"\.put\(([^()]*)\)", b[1])) + ")", text[: k + 1])
            p = Parser(text + " ;")
            p.take("{")
            levels[l[1]] = plain(p.args("}"))
        out[m[1].lower()] = levels
    w = s[s.index("WANDERING_TRADER_TRADES = ") : s.index("EXPERIMENTAL_TRADES = ")]
    pools = []
    for m in re.finditer(r"new VillagerTrades\.ItemListing\[\]\{", w):
        text = w[m.end() - 1 :]
        depth = 0
        for k, c in enumerate(text):
            depth += (c == "{") - (c == "}")
            if depth == 0:
                break
        p = Parser(text[: k + 1] + " ;")
        p.take("{")
        amount = int(re.match(r"\s*,\s*(\d+)", text[k + 1 :])[1])
        pools.append([plain(p.args("}")), amount])
    out["wandering_trader"] = pools
    return out


if __name__ == "__main__":
    t = trades()
    for k, v in t.items():
        print(k, {l: len(x) for l, x in v.items()} if isinstance(v, dict) else [(len(x[0]), x[1]) for x in v])
    print(t["farmer"]["4"], t["cartographer"], t["fisherman"]["5"], t["wandering_trader"][0], sep="\n")
