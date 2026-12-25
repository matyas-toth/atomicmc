"""Print methods of decompiled classes: jm.py <Class or dir/glob> <method,...>; keeps overloads and any signature."""
import glob, os, re, sys

ROOT = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))), ".research", "mojmap-src", "net", "minecraft")


def files(pat):
    out = []
    for p in pat.split(","):
        out += glob.glob(os.path.join(ROOT, "**", p + ".java"), recursive=True)
    return sorted(set(out))


def main():
    names = sys.argv[2].split(",")
    for f in files(sys.argv[1]):
        lines = open(f, encoding="utf8").read().split("\n")
        print("//", os.path.basename(f)[:-5])
        i = 0
        while i < len(lines):
            m = re.match(r"^( +)(?!return|new |throw|else)[\w@<>\[\], .?&]*?[\w>\]] (\w+)\(", lines[i])
            if m and (m.group(2) in names or names == ["*"]) and not lines[i].rstrip().endswith(";"):
                ind = m.group(1)
                while True:
                    print(lines[i][3:])
                    if lines[i].startswith(ind + "}"):
                        break
                    i += 1
                    if i >= len(lines):
                        break
            i += 1


main()
