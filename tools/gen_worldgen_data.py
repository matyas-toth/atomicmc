"""
Compile official Minecraft Java Edition 1.21.8 worldgen JSON assets into compact,
zero-JSON-at-runtime Rust `.rodata` tables + binary 6D MultiNoiseBiomeSource R-tree.

Inputs:
  - .research/upstreams/ferrumc/assets/extracted/noise_parameters.json
  - .research/upstreams/ferrumc/assets/extracted/density_function.json
  - .research/upstreams/ferrumc/assets/extracted/multi_noise_biome_tree.json
  - crates/atomic-protocol/data/registry_packets.json (for exact wire biome IDs!)

Outputs:
  - crates/atomic-world/src/generated_worldgen/mod.rs
  - crates/atomic-world/src/generated_worldgen/biome_tree.bin
"""

import json
import os
import struct

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FERRUM_EXT = os.path.join(ROOT, ".research", "upstreams", "ferrumc", "assets", "extracted")
REG_PACKETS = os.path.join(ROOT, "crates", "atomic-protocol", "data", "registry_packets.json")
OUT_DIR = os.path.join(ROOT, "crates", "atomic-world", "src", "generated_worldgen")


def strip_ns(s: str) -> str:
    return s[10:] if s.startswith("minecraft:") else s


def fmt_f64(v: float) -> str:
    if v == float("inf"):
        return "f64::INFINITY"
    if v == float("-inf"):
        return "f64::NEG_INFINITY"
    s = repr(float(v))
    if "." not in s and "e" not in s and "E" not in s:
        s += ".0"
    return s


def fmt_f32(v: float) -> str:
    s = repr(float(v))
    if "." not in s and "e" not in s and "E" not in s:
        s += ".0"
    return s + "f32"


def main():
    os.makedirs(OUT_DIR, exist_ok=True)

    noise_params_raw = json.load(open(os.path.join(FERRUM_EXT, "noise_parameters.json"), "r", encoding="utf-8"))
    df_all = json.load(open(os.path.join(FERRUM_EXT, "density_function.json"), "r", encoding="utf-8"))
    biome_tree_raw = json.load(open(os.path.join(FERRUM_EXT, "multi_noise_biome_tree.json"), "r", encoding="utf-8"))
    reg_pkts = json.load(open(REG_PACKETS, "r", encoding="utf-8"))

    # Exact alphabetical wire biome registry IDs sent in RegistryData
    biome_names = sorted(reg_pkts["minecraft:worldgen/biome"].keys())
    biome_name_to_id = {name: idx for idx, name in enumerate(biome_names)}

    # 1. Compile all 60 official noise_parameters
    noise_names = sorted(noise_params_raw.keys())
    noise_name_to_id = {name: idx for idx, name in enumerate(noise_names)}

    # 2. Hash-cons Overworld DensityFunction DAG + Splines
    df_nodes = []
    df_key_to_id = {}

    spline_nodes = []
    spline_points = []
    spline_key_to_id = {}

    def intern_df(node: dict) -> int:
        key = json.dumps(node, sort_keys=True)
        if key in df_key_to_id:
            return df_key_to_id[key]

        cls = node["_class"]
        val = node.get("value")

        if cls == "Constant":
            expr = f"DfNode::Constant({fmt_f64(val['value'])})"
        elif cls == "BlendAlpha":
            expr = "DfNode::BlendAlpha"
        elif cls == "BlendOffset":
            expr = "DfNode::BlendOffset"
        elif cls == "BlendDensity":
            inp = intern_df(val["input"])
            expr = f"DfNode::BlendDensity({inp})"
        elif cls == "Noise":
            nid = noise_name_to_id[strip_ns(val["noise"])]
            expr = f"DfNode::Noise {{ noise: {nid}, xz_scale: {fmt_f64(val['xzScale'])}, y_scale: {fmt_f64(val['yScale'])} }}"
        elif cls == "ShiftA":
            nid = noise_name_to_id[strip_ns(val["offsetNoise"])]
            expr = f"DfNode::ShiftA({nid})"
        elif cls == "ShiftB":
            nid = noise_name_to_id[strip_ns(val["offsetNoise"])]
            expr = f"DfNode::ShiftB({nid})"
        elif cls == "ShiftedNoise":
            sx = intern_df(val["shiftX"])
            sy = intern_df(val["shiftY"])
            sz = intern_df(val["shiftZ"])
            nid = noise_name_to_id[strip_ns(val["noise"])]
            expr = (
                f"DfNode::ShiftedNoise {{ shift_x: {sx}, shift_y: {sy}, shift_z: {sz}, "
                f"xz_scale: {fmt_f64(val['xzScale'])}, y_scale: {fmt_f64(val['yScale'])}, noise: {nid} }}"
            )
        elif cls == "InterpolatedNoiseSampler":
            expr = (
                f"DfNode::BlendedNoise {{ xz_scale: {fmt_f64(val['xzScale'])}, y_scale: {fmt_f64(val['yScale'])}, "
                f"xz_factor: {fmt_f64(val['xzFactor'])}, y_factor: {fmt_f64(val['yFactor'])}, "
                f"smear: {fmt_f64(val['smearScaleMultiplier'])} }}"
            )
        elif cls == "YClampedGradient":
            expr = (
                f"DfNode::YClampedGradient {{ from_y: {int(val['fromY'])}, to_y: {int(val['toY'])}, "
                f"from_val: {fmt_f64(val['fromValue'])}, to_val: {fmt_f64(val['toValue'])} }}"
            )
        elif cls == "Clamp":
            inp = intern_df(val["input"])
            expr = f"DfNode::Clamp {{ input: {inp}, min_val: {fmt_f64(val['minValue'])}, max_val: {fmt_f64(val['maxValue'])} }}"
        elif cls == "LinearOperation":
            inp = intern_df(val["input"])
            op = "LinearOp::Add" if val["specificType"] == "ADD" else "LinearOp::Mul"
            expr = f"DfNode::Linear {{ op: {op}, input: {inp}, arg: {fmt_f64(val['argument'])} }}"
        elif cls == "BinaryOperation":
            a = intern_df(val["argument1"])
            b = intern_df(val["argument2"])
            op_map = {"ADD": "BinOp::Add", "MUL": "BinOp::Mul", "MIN": "BinOp::Min", "MAX": "BinOp::Max"}
            expr = f"DfNode::Binary {{ op: {op_map[val['type']]}, a: {a}, b: {b} }}"
        elif cls == "UnaryOperation":
            inp = intern_df(val["input"])
            op_map = {
                "ABS": "UnaryOp::Abs",
                "SQUARE": "UnaryOp::Square",
                "CUBE": "UnaryOp::Cube",
                "HALF_NEGATIVE": "UnaryOp::HalfNegative",
                "QUARTER_NEGATIVE": "UnaryOp::QuarterNegative",
                "SQUEEZE": "UnaryOp::Squeeze",
            }
            expr = f"DfNode::Unary {{ op: {op_map[val['type']]}, input: {inp} }}"
        elif cls == "RangeChoice":
            inp = intern_df(val["input"])
            in_r = intern_df(val["whenInRange"])
            out_r = intern_df(val["whenOutOfRange"])
            expr = (
                f"DfNode::RangeChoice {{ input: {inp}, min_inc: {fmt_f64(val['minInclusive'])}, "
                f"max_exc: {fmt_f64(val['maxExclusive'])}, when_in: {in_r}, when_out: {out_r} }}"
            )
        elif cls == "WeirdScaledSampler":
            inp = intern_df(val["input"])
            nid = noise_name_to_id[strip_ns(val["noise"])]
            is_type2 = "true" if val["rarityValueMapper"] == "TYPE2" else "false"
            expr = f"DfNode::WeirdScaled {{ input: {inp}, noise: {nid}, is_type2: {is_type2} }}"
        elif cls == "Wrapping":
            wrapped = intern_df(val["wrapped"])
            wmap = {
                "FlatCache": "WrapKind::FlatCache",
                "Cache2D": "WrapKind::Cache2D",
                "CacheOnce": "WrapKind::CacheOnce",
                "Interpolated": "WrapKind::Interpolated",
            }
            expr = f"DfNode::Wrap {{ kind: {wmap[val['type']]}, inner: {wrapped} }}"
        elif cls == "Spline":
            sp_id = intern_spline(val["spline"])
            expr = f"DfNode::Spline({sp_id})"
        elif cls == "EndIslands":
            expr = "DfNode::EndIslands"
        else:
            raise ValueError(f"Unknown DfNode class: {cls}")

        idx = len(df_nodes)
        df_nodes.append(expr)
        df_key_to_id[key] = idx
        return idx

    def intern_spline(sp: dict) -> int:
        key = json.dumps(sp, sort_keys=True)
        if key in spline_key_to_id:
            return spline_key_to_id[key]

        t = sp["_type"]
        if t == "fixed":
            fv = sp["value"]["value"] if isinstance(sp["value"], dict) else sp["value"]
            expr = f"SplineNode::Fixed({fmt_f32(fv)})"
            idx = len(spline_nodes)
            spline_nodes.append(expr)
            spline_key_to_id[key] = idx
            return idx

        assert t == "standard", f"Unexpected spline type {t}"
        v = sp["value"]
        coord_df = intern_df(v["locationFunction"])
        locs = v["locations"]
        vals = v["values"]
        derivs = v["derivatives"]
        child_ids = [intern_spline(c) for c in vals]

        pt_start = len(spline_points)
        for loc, cid, der in zip(locs, child_ids, derivs):
            spline_points.append((float(loc), cid, float(der)))
        pt_len = len(locs)

        expr = f"SplineNode::Curve {{ coord_df: {coord_df}, pt_start: {pt_start}, pt_len: {pt_len} }}"
        idx = len(spline_nodes)
        spline_nodes.append(expr)
        spline_key_to_id[key] = idx
        return idx

    ow = df_all["overworld"]
    roots = {}
    for k in [
        "barrierNoise",
        "fluidLevelFloodednessNoise",
        "fluidLevelSpreadNoise",
        "lavaNoise",
        "temperature",
        "vegetation",
        "continents",
        "erosion",
        "depth",
        "ridges",
        "initialDensityWithoutJaggedness",
        "finalDensity",
        "veinToggle",
        "veinRidged",
        "veinGap",
    ]:
        roots[k] = intern_df(ow[k])

    # Nether & End official MC 1.21.8 DensityFunction roots!
    nether_df = df_all["nether"]
    roots["netherTemperature"] = intern_df(nether_df["temperature"])
    roots["netherVegetation"] = intern_df(nether_df["vegetation"])
    roots["netherFinalDensity"] = intern_df(nether_df["finalDensity"])
    end_df = df_all["end"]
    roots["endFinalDensity"] = intern_df(end_df["finalDensity"])

    # Official 5-biome Nether climate points: (temp_10k, hum_10k, offset_10k, wire_biome_id)
    nether_biome_points = []
    for leaf in biome_tree_raw["nether"]["subTree"]:
        bname = strip_ns(leaf["biome"])
        bid = biome_name_to_id[bname]
        ps = leaf["parameters"]
        nether_biome_points.append((int(ps[0]["min"]), int(ps[1]["min"]), int(ps[6]["min"]), bid))

    # 3. Compile Overworld 6D MultiNoiseBiomeSource R-tree into flat binary `biome_tree.bin`
    # Node layout (36 bytes, little-endian):
    #   7 * (i16 min, i16 max) = 28 bytes (all params fit easily in i16: range [-15000..15000]!)
    #   u32 child_start (or biome_id if is_leaf)
    #   u16 child_count (0 => leaf!)
    #   u16 pad
    tree_nodes = []  # list of (params_14_i16, child_start_or_biome, child_count)

    def flatten_tree(node: dict) -> int:
        params = node["parameters"]
        p14 = []
        for p in params:
            mn = int(p["min"])
            mx = int(p["max"])
            assert -32768 <= mn <= 32767 and -32768 <= mx <= 32767, f"Param overflow: {mn}..{mx}"
            p14.append(mn)
            p14.append(mx)
        assert len(p14) == 14

        if node.get("_type") == "leaf":
            bname = strip_ns(node["biome"])
            bid = biome_name_to_id[bname]
            idx = len(tree_nodes)
            tree_nodes.append((p14, bid, 0))
            return idx

        # Allocate children contiguously using BFS/post-reserve order
        idx = len(tree_nodes)
        tree_nodes.append((p14, 0, 0))  # placeholder
        return idx

    # Better: build BFS-style so every internal node's children are strictly contiguous!
    tree_nodes = []
    queue = []

    def add_placeholder(node: dict) -> int:
        params = node["parameters"]
        p14 = []
        for p in params:
            p14.append(int(p["min"]))
            p14.append(int(p["max"]))
        idx = len(tree_nodes)
        if node.get("_type") == "leaf":
            bid = biome_name_to_id[strip_ns(node["biome"])]
            tree_nodes.append([p14, bid, 0])
        else:
            tree_nodes.append([p14, 0, 0])
            queue.append((idx, node["subTree"]))
        return idx

    add_placeholder(biome_tree_raw["overworld"])
    qi = 0
    while qi < len(queue):
        parent_idx, children = queue[qi]
        qi += 1
        child_start = len(tree_nodes)
        for ch in children:
            add_placeholder(ch)
        tree_nodes[parent_idx][1] = child_start
        tree_nodes[parent_idx][2] = len(children)

    bin_path = os.path.join(OUT_DIR, "biome_tree.bin")
    with open(bin_path, "wb") as bf:
        for p14, cstart, ccnt in tree_nodes:
            bf.write(struct.pack("<14hIHH", *p14, cstart, ccnt, 0))

    # Write Rust module
    mod_path = os.path.join(OUT_DIR, "mod.rs")
    with open(mod_path, "w", encoding="utf-8") as f:
        f.write("// AUTO-GENERATED by tools/gen_worldgen_data.py from official MC 1.21.8 worldgen assets.\n")
        f.write("// Zero JSON parsing at runtime, 100% .rodata, 0 B/tenant RAM.\n\n")
        f.write("#[derive(Debug, Clone, Copy)]\n")
        f.write("pub struct NoiseParamDef {\n")
        f.write("    pub name: &'static str,\n")
        f.write("    pub first_octave: i32,\n")
        f.write("    pub amplitudes: &'static [f64],\n")
        f.write("}\n\n")

        f.write(f"pub const NUM_NOISES: usize = {len(noise_names)};\n")
        f.write("pub static NOISE_PARAMS: &[NoiseParamDef] = &[\n")
        for name in noise_names:
            np = noise_params_raw[name]
            amps = ", ".join(fmt_f64(a) for a in np["amplitudes"])
            f.write(f'    NoiseParamDef {{ name: "{name}", first_octave: {int(np["firstOctave"])}, amplitudes: &[{amps}] }},\n')
        f.write("];\n\n")

        f.write("pub static BIOME_NAMES: &[&str] = &[\n")
        for bname in biome_names:
            f.write(f'    "{bname}",\n')
        f.write("];\n\n")

        f.write("#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum LinearOp { Add, Mul }\n")
        f.write("#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum BinOp { Add, Mul, Min, Max }\n")
        f.write("#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum UnaryOp { Abs, Square, Cube, HalfNegative, QuarterNegative, Squeeze }\n")
        f.write("#[derive(Debug, Clone, Copy, PartialEq, Eq)]\npub enum WrapKind { FlatCache, Cache2D, CacheOnce, Interpolated }\n\n")

        f.write("#[derive(Debug, Clone, Copy)]\n")
        f.write("pub enum DfNode {\n")
        f.write("    Constant(f64),\n")
        f.write("    BlendAlpha,\n")
        f.write("    BlendOffset,\n")
        f.write("    BlendDensity(u16),\n")
        f.write("    Noise { noise: u8, xz_scale: f64, y_scale: f64 },\n")
        f.write("    ShiftA(u8),\n")
        f.write("    ShiftB(u8),\n")
        f.write("    ShiftedNoise { shift_x: u16, shift_y: u16, shift_z: u16, xz_scale: f64, y_scale: f64, noise: u8 },\n")
        f.write("    BlendedNoise { xz_scale: f64, y_scale: f64, xz_factor: f64, y_factor: f64, smear: f64 },\n")
        f.write("    YClampedGradient { from_y: i32, to_y: i32, from_val: f64, to_val: f64 },\n")
        f.write("    Clamp { input: u16, min_val: f64, max_val: f64 },\n")
        f.write("    Linear { op: LinearOp, input: u16, arg: f64 },\n")
        f.write("    Binary { op: BinOp, a: u16, b: u16 },\n")
        f.write("    Unary { op: UnaryOp, input: u16 },\n")
        f.write("    RangeChoice { input: u16, min_inc: f64, max_exc: f64, when_in: u16, when_out: u16 },\n")
        f.write("    WeirdScaled { input: u16, noise: u8, is_type2: bool },\n")
        f.write("    Wrap { kind: WrapKind, inner: u16 },\n")
        f.write("    Spline(u16),\n")
        f.write("    EndIslands,\n")
        f.write("}\n\n")

        f.write("#[derive(Debug, Clone, Copy)]\n")
        f.write("pub struct SplinePoint {\n")
        f.write("    pub location: f32,\n")
        f.write("    pub value_node: u16,\n")
        f.write("    pub derivative: f32,\n")
        f.write("}\n\n")

        f.write("#[derive(Debug, Clone, Copy)]\n")
        f.write("pub enum SplineNode {\n")
        f.write("    Fixed(f32),\n")
        f.write("    Curve { coord_df: u16, pt_start: u16, pt_len: u16 },\n")
        f.write("}\n\n")

        f.write(f"pub const NUM_DF_NODES: usize = {len(df_nodes)};\n")
        f.write("pub static DF_NODES: &[DfNode] = &[\n")
        for expr in df_nodes:
            f.write(f"    {expr},\n")
        f.write("];\n\n")

        f.write("pub static SPLINE_POINTS: &[SplinePoint] = &[\n")
        for loc, cid, der in spline_points:
            f.write(f"    SplinePoint {{ location: {fmt_f32(loc)}, value_node: {cid}, derivative: {fmt_f32(der)} }},\n")
        f.write("];\n\n")

        f.write("pub static SPLINE_NODES: &[SplineNode] = &[\n")
        for expr in spline_nodes:
            f.write(f"    {expr},\n")
        f.write("];\n\n")

        for k, rid in roots.items():
            cname = "DF_" + "".join(("_" + c if c.isupper() else c) for c in k).upper()
            f.write(f"pub const {cname}: u16 = {rid};\n")

        f.write(f"\npub const BIOME_TREE_NODE_COUNT: usize = {len(tree_nodes)};\n")
        f.write("pub const BIOME_TREE_BYTES: &[u8] = include_bytes!(\"biome_tree.bin\");\n\n")
        f.write(f"pub const NETHER_BIOME_POINTS: [(i64, i64, i64, u8); {len(nether_biome_points)}] = [\n")
        for t, h, off, bid in nether_biome_points:
            f.write(f"    ({t}, {h}, {off}, {bid}),\n")
        f.write("];\n\n")
        for end_b in ("the_end", "end_highlands", "end_midlands", "small_end_islands", "end_barrens"):
            f.write(f"pub const BIOME_ID_{end_b.upper()}: u8 = {biome_name_to_id[end_b]};\n")

    print(
        f"Generated crates/atomic-world/src/generated_worldgen/ successfully!\n"
        f"  Noises:      {len(noise_names)}\n"
        f"  DfNodes:     {len(df_nodes)} (hash-consed DAG)\n"
        f"  SplineNodes: {len(spline_nodes)} ({len(spline_points)} points)\n"
        f"  BiomeTree:   {len(tree_nodes)} R-tree nodes ({os.path.getsize(bin_path):,} bytes)\n"
        f"  Biomes:      {len(biome_names)}"
    )


if __name__ == "__main__":
    main()
