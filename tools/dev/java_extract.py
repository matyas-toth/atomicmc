"""Extract methods from decompiled Java classes, compactly.
usage: java_extract.py <Class,Class|@pkgdir> <method,method|*> [--except m,m]
"""
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from research_dir import RESEARCH  # noqa: E402

ROOT = os.path.join(RESEARCH, "mojmap-src")
_idx = {}


def index():
    if not _idx:
        for dp, _, fs in os.walk(ROOT):
            for f in fs:
                if f.endswith(".java"):
                    _idx.setdefault(f[:-5], os.path.join(dp, f))
    return _idx


def compact(txt):
    out = []
    for line in txt.split("\n"):
        t = line.rstrip()
        if not t.strip():
            continue
        if t.strip() in ("@Override", "@Nullable", "@VisibleForTesting"):
            continue
        out.append(t)
    r = "\n".join(out)
    r = re.sub(r"\(\n\s+", "(", r)
    r = re.sub(r",\n\s+", ", ", r)
    r = re.sub(r"\n\s+\)", ")", r)
    r = re.sub(r"\n\s+(&&|\|\||\?|:|\.)", r" \1", r)
    r = re.sub(r"\n(\s*)}\s*\n\s*else", r"\n\1} else", r)
    r = re.sub(r"^( +)", lambda m: " " * (len(m.group(1)) // 3), r, flags=re.M)
    for a, b in [("BlockState state, LevelReader level, ScheduledTickAccess scheduledTickAccess, BlockPos pos, Direction direction, BlockPos neighborPos, BlockState neighborState, RandomSource random", "USARGS"),
                 ("BlockState state, ServerLevel level, BlockPos pos, RandomSource random", "TKARGS"),
                 ("super.updateShape(state, level, scheduledTickAccess, pos, direction, neighborPos, neighborState, random)", "super.updateShape(..)"),
                 ("BlockStateProperties.", ""), ("Direction.", ""), ("defaultBlockState()", "dflt()"), ("Blocks.", "B."),
                 ("level.getBlockState", "level.gbs"), ("protected ", ""), ("public ", ""), ("private ", ""), ("static ", "")]:
        r = r.replace(a, b)
    r = re.sub(r"\s*if \(state.getValue\((?:\w+\.)?WATERLOGGED\)\) \{\s*scheduledTickAccess.scheduleTick\(pos, Fluids.WATER, Fluids.WATER.getTickDelay\(level\)\);\s*\}", r"\n  WL;", r)
    r = re.sub(r"if \((!?)GlobalConfiguration.get\(\).blockUpdates.\w+\)", r"if (\1cfgOff)", r)
    # single-statement blocks
    r = re.sub(r"\{\n\s*([^\n{}]*;)\n\s*\}", r"{ \1 }", r)
    return r


METH = re.compile(r"^   (?:@\w+\s+)*(?:public|protected|private|static|final|abstract|default|<|boolean|void|int|float|double|[A-Z])[^=;{]*?\b(\w+)\([^;{]*\)[^;{]*\{", re.M)


def methods(src):
    res = []
    for m in METH.finditer(src):
        if not re.match(r"^   \S", m.group(0)):
            continue
        i = m.end() - 1
        d = 0
        j = i
        while j < len(src):
            c = src[j]
            if c == '"':
                j += 1
                while src[j] != '"':
                    j += 2 if src[j] == "\\" else 1
            elif c == "'":
                j += 1
                while src[j] != "'":
                    j += 2 if src[j] == "\\" else 1
            elif c == "{":
                d += 1
            elif c == "}":
                d -= 1
                if d == 0:
                    break
            j += 1
        res.append((m.group(1), src[m.start():j + 1]))
    return res


SKIP = {"codec", "getShape", "createBlockStateDefinition", "rotate", "mirror", "animateTick", "getFluidState", "isPathfindable", "getOcclusionShape",
        "getCollisionShape", "getRenderShape", "propagatesSkylightDown", "getVisualShape", "getShadeBrightness"}


def main():
    cl, ms = sys.argv[1], sys.argv[2]
    exc = set(sys.argv[4].split(",")) if len(sys.argv) > 4 else set()
    idx = index()
    if cl.startswith("@"):
        pkg = cl[1:]
        classes = sorted(k for k, v in idx.items() if os.path.dirname(v).replace("\\", "/").endswith(pkg))
    else:
        classes = cl.split(",")
    want = None if ms == "*" else set(ms.split(","))
    for c in classes:
        if c not in idx:
            print("?? " + c)
            continue
        src = open(idx[c], encoding="utf-8").read()
        found = [(n, t) for n, t in methods(src) if (want is None and n not in SKIP or want and n in want) and n not in exc and n != c]
        if not found:
            continue
        m = re.search(r"class \w+(?:<[^>]*>)? extends (\w+)", src)
        print("## " + c + " " + (m.group(1) if m else ""))
        if want is None:
            for l in re.findall(r"^   (?:public |private |protected )(?:static )?(?:final )?[^\n(]*(?:= [^\n]*)?;", src, re.M):
                if "CODEC" not in l and "=" in l and "VoxelShape" not in l and "Property" not in l:
                    print(compact(l))
        for _, t in found:
            print(compact(t))


main()
