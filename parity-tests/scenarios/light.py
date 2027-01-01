"""Sky and block light: what a client is told about it when it loads the chunks around some building."""

from __future__ import annotations

from harness.dsl import Scenario, ScenarioContext
from harness.mc_protocol import decode_chunk_light

# Around the arena at 160 120 0, on both sides of chunk borders.
BUILDS: dict[str, list[str]] = {
    "open_sky": [],
    "roof": ["fill 164 126 4 172 126 12 stone"],
    "dark_room": ["fill 164 120 4 176 126 12 stone hollow"],
    "torch_in_room": ["fill 164 120 4 176 126 12 stone hollow", "setblock 170 121 8 torch"],
    "torch_removed": ["fill 164 120 4 176 126 12 stone hollow", "setblock 170 121 8 torch", "setblock 174 121 8 lantern", "setblock 170 121 8 air"],
    "door_opened": ["fill 164 120 4 176 126 12 stone hollow", "fill 164 121 7 164 122 8 air"],
    "roof_opened": ["fill 164 120 4 176 126 12 stone hollow", "fill 169 126 7 171 126 9 air"],
    "roof_closed": ["fill 164 120 4 176 126 12 stone hollow", "fill 169 126 7 171 126 9 air", "fill 169 126 7 171 126 9 stone"],
    "glass_and_leaves": ["fill 164 120 4 176 126 12 stone hollow", "fill 165 126 5 169 126 11 glass", "fill 170 126 5 175 126 11 oak_leaves[persistent=true]"],
    "tinted_and_ice": ["fill 164 120 4 176 126 12 stone hollow", "fill 165 126 5 169 126 11 tinted_glass", "fill 170 126 5 175 126 11 ice"],
    "water": ["fill 164 120 4 172 128 12 glass hollow", "fill 165 121 5 171 127 11 water", "setblock 168 121 8 sea_lantern"],
    "slabs": ["fill 164 126 4 172 126 12 oak_slab[type=bottom]", "fill 164 122 4 172 122 12 oak_slab[type=top]", "setblock 168 121 8 torch"],
    "stairs": ["fill 164 126 4 172 126 12 oak_stairs[facing=north]", "fill 164 123 4 172 123 12 oak_stairs[facing=east,half=top]", "setblock 168 121 8 glowstone"],
    "slab_box": [
        "fill 166 121 6 170 125 10 stone hollow",
        "fill 167 125 7 169 125 9 oak_slab[type=top]",
        "setblock 168 122 8 torch",
        "setblock 166 123 8 oak_stairs[facing=east]",
        "setblock 170 123 8 oak_stairs[facing=east]",
        "setblock 168 123 6 oak_slab[type=bottom]",
        "setblock 168 123 10 snow[layers=7]",
    ],
    "odd_shapes": [
        "fill 164 120 4 176 126 12 stone hollow",
        "setblock 166 126 6 farmland",
        "setblock 168 126 6 dirt_path",
        "setblock 170 126 6 enchanting_table",
        "setblock 172 126 6 daylight_detector",
        "setblock 166 126 9 stonecutter",
        "setblock 168 126 9 lectern",
        "setblock 170 126 9 snow[layers=8]",
        "setblock 172 126 9 piston[facing=up,extended=true]",
        "setblock 174 126 9 end_portal_frame",
    ],
    "many_lamps": ["fill 164 121 4 176 121 12 redstone_lamp[lit=true]", "fill 164 124 4 176 124 12 shroomlight replace air"],
    "every_brightness": [f"setblock {162 + i * 2} 121 {2 + i % 4 * 3} light[level={i}]" for i in range(16)],
    "border_glow": ["setblock 159 122 -1 glowstone", "setblock 176 122 15 soul_lantern", "setblock 175 122 16 redstone_torch"],
    "high_and_low": ["setblock 165 300 5 glowstone", "setblock 170 319 9 glowstone", "fill 162 200 2 173 200 13 stone", "setblock 167 -63 7 glowstone"],
    # Blocks that fill their space and still let light through
    "seen_through": [
        "fill 164 120 4 176 126 12 stone hollow",
        "fill 165 126 5 166 126 11 slime_block",
        "fill 168 126 5 168 126 11 shulker_box",
        "fill 170 126 5 170 126 11 spawner",
        "fill 172 126 5 172 126 11 mangrove_roots",
        "fill 174 126 5 175 126 11 barrier",
    ],
    "under_water": [
        "fill 164 120 4 176 126 12 stone hollow",
        "fill 165 126 5 167 126 11 oak_slab[waterlogged=true]",
        "fill 169 126 5 170 126 11 mangrove_roots[waterlogged=true]",
        "fill 172 126 5 172 126 11 iron_bars[waterlogged=true]",
        "fill 174 126 5 175 126 11 honey_block",
    ],
}


def rows(layer: bytes | None) -> object:
    """A layer in short: one value if it is the same everywhere, else 16 levels of hexadecimal digits."""
    # Whether an empty layer comes without data or as zeros depends on what was there before.
    if layer is None or not any(layer):
        return "empty"
    digits = "".join(f"{b & 15:x}{b >> 4:x}" for b in layer)
    if digits == digits[0] * 4096:
        return digits[0]
    return [digits[i : i + 256] if len(set(digits[i : i + 256])) > 1 else digits[i] for i in range(0, 4096, 256)]


# Whatever others left behind casts shadows too.
CLEAN = [
    "gamemode spectator",
    *(f"fill {x} {y} -36 {x + 28} {min(y + 7, 319)} 50 air" for y in range(-60, 320, 8) for x in (125, 154, 183)),
    *(f"fill {x} {y} -36 {x + 28} {y} 50 {b}" for y, b in ((-61, "grass_block"), (-62, "dirt"), (-63, "dirt")) for x in (125, 154, 183)),
    "fill 152 118 -8 168 119 8 stone",
    "setblock 167 -63 7 dirt",
    "gamemode survival",
]


def _make(name: str, build: list[str]) -> Scenario:
    def run(ctx: ScenarioContext) -> None:
        for line in CLEAN + build:
            ctx.ask(line)
        ctx.bot.drain(0.5)
        # Away and back: the chunks are sent anew.
        ctx.ask("tp @s 800 120 0")
        ctx.bot.drain_until(lambda c: (50, 0) in c.chunks, timeout=20.0)
        ctx.bot.drain(0.5)
        around = [(10, 0), (9, 0), (11, 0), (10, -1), (11, 1)]
        for c in around:
            ctx.bot.chunks.pop(c, None)
        ctx.ask("tp @s 160.5 120 0.5")
        ctx.bot.drain_until(lambda c: all(k in c.chunks for k in around), timeout=20.0)
        for c in around:
            light = decode_chunk_light(ctx.bot.chunks[c].raw)
            for kind in ("sky", "block"):
                layers = light[kind]
                ctx.record_check(f"{kind}_{c[0]}_{c[1]}", {str(i): rows(layers[i]) for i in sorted(layers)})
        for line in CLEAN:
            ctx.ask(line)

    return Scenario(id=f"light_{name}", category="light", description=f"Light around: {name}", run_fn=run, use_tick_freeze=False)


def get_scenarios() -> list[Scenario]:
    return [_make(k, v) for k, v in BUILDS.items()]
