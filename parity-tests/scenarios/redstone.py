"""Hand-written Redstone scenarios (16 scenarios): power, repeaters, comparators, torches, observers, pistons, hoppers, contraptions."""

from __future__ import annotations

from harness.dsl import Scenario, ScenarioContext


def _sc_redstone_wire_signal_decay(ctx: ScenarioContext) -> None:
    """Power strength decays from 15 down to 0 across 16 redstone dust blocks."""
    ctx.setblock(-7, 0, 0, "redstone_block")
    for dx in range(-6, 9):
        ctx.setblock(dx, 0, 0, "redstone_wire")
    ctx.step_ticks(2)
    states = {str(dx + 7): ctx.get_block(dx, 0, 0) for dx in range(-6, 9)}
    ctx.record_check("wire_decay_states", states, kind="exact")


def _sc_redstone_lever_and_lamp(ctx: ScenarioContext) -> None:
    """Flicking a lever powers an adjacent redstone_lamp and unpowers it on second toggle."""
    lx, ly, lz = ctx.setblock(2, 0, 0, "lever[face=floor,facing=north,powered=false]")
    ctx.setblock(3, 0, 0, "redstone_lamp")
    ctx.step_ticks(2)
    before = ctx.get_block(3, 0, 0)
    ctx.bot.send_place(lx, ly, lz, face=1)
    ctx.step_ticks(2)
    lit = ctx.get_block(3, 0, 0)
    ctx.bot.send_place(lx, ly, lz, face=1)
    ctx.step_ticks(6)
    unlit = ctx.get_block(3, 0, 0)
    ctx.record_check("lamp_before", before, kind="exact")
    ctx.record_check("lamp_lit", lit, kind="exact")
    ctx.record_check("lamp_unlit_after_6t", unlit, kind="exact")


def _make_repeater_delay_scenario(delay_setting: int) -> Scenario:
    expected_ticks = delay_setting * 2

    def run(ctx: ScenarioContext) -> None:
        ctx.setblock(2, 0, 0, f"repeater[facing=west,delay={delay_setting},powered=false]")
        ctx.setblock(3, 0, 0, "redstone_wire")
        ctx.step_ticks(2)
        ctx.setblock(1, 0, 0, "redstone_block")
        samples = {}
        for t in range(1, expected_ticks + 3):
            ctx.step_ticks(1)
            samples[f"t{t}"] = {
                "rep": ctx.get_block(2, 0, 0),
                "out": ctx.get_block(3, 0, 0),
            }
        ctx.record_check("repeater_timeline", samples, kind="exact")

    return Scenario(
        id=f"redstone_repeater_delay_{delay_setting}_{expected_ticks}t",
        category="redstone",
        description=f"Repeater delay={delay_setting} ({expected_ticks} game ticks) propagation",
        run_fn=run,
        meta={"delay_setting": delay_setting, "expected_ticks": expected_ticks},
    )


def _sc_repeater_side_locking(ctx: ScenarioContext) -> None:
    """Side-powered repeater locks target repeater state even when main input turns off."""
    ctx.setblock(2, 0, 0, "repeater[facing=west,delay=1]")
    ctx.setblock(2, 0, 1, "repeater[facing=south,delay=1]")
    ctx.setblock(3, 0, 0, "redstone_wire")
    # Power main input first -> output turns ON
    ctx.setblock(1, 0, 0, "redstone_block")
    ctx.step_ticks(4)
    st_on = ctx.get_block(2, 0, 0)
    # Lock from side -> locked=true
    ctx.setblock(2, 0, 2, "redstone_block")
    ctx.step_ticks(4)
    st_locked = ctx.get_block(2, 0, 0)
    # Remove main input -> output MUST stay powered while locked!
    ctx.setblock(1, 0, 0, "air")
    ctx.step_ticks(6)
    st_held = ctx.get_block(2, 0, 0)
    # Unlock side -> output drops!
    ctx.setblock(2, 0, 2, "air")
    ctx.step_ticks(6)
    st_unlocked = ctx.get_block(2, 0, 0)
    ctx.record_check("on", st_on, kind="exact")
    ctx.record_check("locked", st_locked, kind="exact")
    ctx.record_check("held_while_locked", st_held, kind="exact")
    ctx.record_check("dropped_after_unlock", st_unlocked, kind="exact")


def _sc_comparator_compare_and_subtract(ctx: ScenarioContext) -> None:
    """Comparator in compare mode vs subtract mode with rear power 14 and side power 10."""
    # Compare mode: rear 14 >= side 10 -> output 14; rear 8 < side 10 -> output 0
    ctx.setblock(2, 0, 0, "comparator[facing=west,mode=compare]")
    ctx.setblock(3, 0, 0, "redstone_wire")
    ctx.setblock(1, 0, 0, "redstone_wire")
    ctx.setblock(0, 0, 0, "redstone_block")  # rear=14
    ctx.setblock(2, 0, 1, "redstone_wire")
    ctx.setblock(2, 0, 2, "redstone_wire")
    ctx.setblock(2, 0, 3, "redstone_wire")
    ctx.setblock(2, 0, 4, "redstone_wire")
    ctx.setblock(2, 0, 5, "redstone_wire")
    ctx.setblock(2, 0, 6, "redstone_block")  # side=10
    ctx.step_ticks(4)
    cmp_out = ctx.get_block(3, 0, 0)

    # Subtract mode: 14 - 10 = 4!
    ctx.setblock(2, 0, 0, "comparator[facing=west,mode=subtract]")
    ctx.step_ticks(4)
    sub_out = ctx.get_block(3, 0, 0)

    ctx.record_check("compare_out", cmp_out, kind="exact")
    ctx.record_check("subtract_out", sub_out, kind="exact")


def _sc_comparator_container_fullness(ctx: ScenarioContext) -> None:
    """Comparator reads chest fullness: empty=0, 1 item=1, full=15."""
    cx, cy, cz = ctx.setblock(1, 0, 0, "chest")
    ctx.setblock(2, 0, 0, "comparator[facing=west,mode=compare]")
    ctx.setblock(3, 0, 0, "redstone_wire")
    ctx.step_ticks(4)
    empty_out = ctx.get_block(3, 0, 0)
    ctx.cmd(f"item replace block {cx} {cy} {cz} container.0 with stone 1")
    ctx.step_ticks(4)
    one_out = ctx.get_block(3, 0, 0)
    # Fill 14 slots with stacks of 64 (~half full -> signal 7 or 8)
    for s in range(14):
        ctx.cmd(f"item replace block {cx} {cy} {cz} container.{s} with stone 64", wait=0.01)
    ctx.step_ticks(4)
    half_out = ctx.get_block(3, 0, 0)
    ctx.record_check("empty_chest_signal", empty_out, kind="exact")
    ctx.record_check("one_item_signal", one_out, kind="exact")
    ctx.record_check("half_chest_signal", half_out, kind="exact")


def _sc_redstone_torch_inversion_2t(ctx: ScenarioContext) -> None:
    """Redstone torch attached to stone block inverts input after 2 game ticks."""
    ctx.setblock(2, 0, 0, "stone")
    ctx.setblock(3, 0, 0, "redstone_wall_torch[facing=east,lit=true]")
    ctx.step_ticks(2)
    t0 = ctx.get_block(3, 0, 0)
    ctx.setblock(1, 0, 0, "redstone_block")
    ctx.step_ticks(1)
    t1 = ctx.get_block(3, 0, 0)
    ctx.step_ticks(1)
    t2 = ctx.get_block(3, 0, 0)
    ctx.step_ticks(1)
    t3 = ctx.get_block(3, 0, 0)
    ctx.record_check("torch_timeline", {"t0": t0, "t1": t1, "t2": t2, "t3": t3}, kind="exact")


def _sc_redstone_torch_burnout(ctx: ScenarioContext) -> None:
    """Self-feedback torch clock burns out after 8 rapid toggles within 60 ticks."""
    ctx.setblock(2, 1, 0, "stone")
    ctx.setblock(3, 1, 0, "redstone_wall_torch[facing=east,lit=true]")
    ctx.setblock(3, 2, 0, "stone")
    ctx.setblock(2, 2, 0, "redstone_wire")
    ctx.step_ticks(50)
    # After 50 ticks, rapid clock has hit 8 toggles -> torch stays unlit!
    s1 = ctx.get_block(3, 1, 0)
    ctx.step_ticks(4)
    s2 = ctx.get_block(3, 1, 0)
    ctx.record_check("torch_at_50t", s1, kind="exact")
    ctx.record_check("torch_at_54t", s2, kind="exact")


def _sc_observer_2t_pulse(ctx: ScenarioContext) -> None:
    """Observer detects block change in front and emits a 2-tick pulse out the back."""
    ctx.setblock(2, 0, 0, "observer[facing=west,powered=false]")
    ctx.setblock(3, 0, 0, "redstone_wire")
    ctx.step_ticks(2)
    ctx.setblock(1, 0, 0, "stone")
    samples = {}
    for t in range(1, 7):
        ctx.step_ticks(1)
        samples[f"t{t}"] = {
            "obs": ctx.get_block(2, 0, 0),
            "wire": ctx.get_block(3, 0, 0),
        }
    ctx.record_check("observer_pulse", samples, kind="exact")


def _sc_piston_push_and_retract(ctx: ScenarioContext) -> None:
    """Normal piston pushes 3 stone blocks and leaves them; sticky piston pulls 1 back."""
    ctx.setblock(2, 0, 0, "piston[facing=east]")
    ctx.setblock(3, 0, 0, "stone")
    ctx.setblock(4, 0, 0, "stone")
    ctx.setblock(5, 0, 0, "stone")
    ctx.setblock(2, 0, 2, "sticky_piston[facing=east]")
    ctx.setblock(3, 0, 2, "gold_block")
    ctx.step_ticks(2)
    # Extend both
    ctx.setblock(1, 0, 0, "redstone_block")
    ctx.setblock(1, 0, 2, "redstone_block")
    ctx.step_ticks(5)
    ext = {
        "p_3": ctx.get_block(3, 0, 0),
        "p_6": ctx.get_block(6, 0, 0),
        "sp_4": ctx.get_block(4, 0, 2),
    }
    # Retract both
    ctx.setblock(1, 0, 0, "air")
    ctx.setblock(1, 0, 2, "air")
    ctx.step_ticks(5)
    ret = {
        "p_4_stays": ctx.get_block(4, 0, 0),
        "sp_3_pulled": ctx.get_block(3, 0, 2),
        "sp_4_air": ctx.get_block(4, 0, 2),
    }
    ctx.record_check("extended", ext, kind="exact")
    ctx.record_check("retracted", ret, kind="exact")


def _sc_piston_push_limit_and_slime(ctx: ScenarioContext) -> None:
    """Piston refuses to push 13 blocks (>12 limit) and sticky piston pulls slime+attached block."""
    # 13 blocks in a row -> must NOT move
    ctx.setblock(-6, 0, -2, "piston[facing=east]")
    for i in range(13):
        ctx.setblock(-5 + i, 0, -2, "stone")
    # Slime attached L-shape (3 blocks total)
    ctx.setblock(1, 0, 2, "sticky_piston[facing=east]")
    ctx.setblock(2, 0, 2, "slime_block")
    ctx.setblock(2, 1, 2, "diamond_block")
    ctx.step_ticks(2)
    ctx.setblock(-7, 0, -2, "redstone_block")
    ctx.setblock(0, 0, 2, "redstone_block")
    ctx.step_ticks(5)
    ctx.record_check("push_limit_13_unmoved", ctx.get_block(-6, 0, -2), kind="exact")
    ctx.record_check("slime_moved", ctx.get_block(3, 0, 2), kind="exact")
    ctx.record_check("slime_carried_diamond", ctx.get_block(3, 1, 2), kind="exact")


def _sc_piston_quasi_connectivity(ctx: ScenarioContext) -> None:
    """Java-Edition QC: piston at (2,0,0) powered diagonally from (2,2,0) extends upon neighbor update."""
    ctx.setblock(2, 0, 0, "piston[facing=east]")
    ctx.setblock(2, 2, 0, "redstone_block")
    ctx.step_ticks(3)
    before_update = ctx.get_block(2, 0, 0)
    # Trigger block update adjacent to piston
    ctx.setblock(2, 0, 1, "stone")
    ctx.step_ticks(4)
    after_update = ctx.get_block(2, 0, 0)
    ctx.record_check("before_neighbor_update", before_update, kind="exact")
    ctx.record_check("after_neighbor_update_qc", after_update, kind="exact")


def _sc_hopper_transfer_and_lock(ctx: ScenarioContext) -> None:
    """Hopper moves 1 item every 8 ticks from top chest to side chest; redstone power locks it."""
    tx, ty, tz = ctx.setblock(2, 2, 0, "chest")
    ctx.setblock(2, 1, 0, "hopper[facing=east]")
    dx, dy, dz = ctx.setblock(3, 1, 0, "chest")
    ctx.cmd(f"item replace block {tx} {ty} {tz} container.0 with emerald 10")
    ctx.step_ticks(24)  # ~3 transfers
    after_24t = ctx.query_data_get(f"block {dx} {dy} {dz}", "Items")
    # Lock hopper with redstone_block underneath
    ctx.setblock(2, 0, 0, "redstone_block")
    ctx.step_ticks(24)
    after_lock = ctx.query_data_get(f"block {dx} {dy} {dz}", "Items")
    ctx.record_check("dest_after_24t", after_24t, kind="exact")
    ctx.record_check("dest_unchanged_while_locked", after_lock == after_24t, kind="exact")


def _sc_dropper_and_dispenser(ctx: ScenarioContext) -> None:
    """Dropper pushes item into adjacent chest; dispenser places water from water_bucket."""
    drx, dry, drz = ctx.setblock(2, 0, 0, "dropper[facing=east]")
    chx, chy, chz = ctx.setblock(3, 0, 0, "chest")
    ctx.cmd(f"item replace block {drx} {dry} {drz} container.0 with diamond 1")

    dix, diy, diz = ctx.setblock(2, 0, 3, "dispenser[facing=east]")
    ctx.cmd(f"item replace block {dix} {diy} {diz} container.0 with water_bucket 1")
    ctx.step_ticks(2)

    ctx.setblock(1, 0, 0, "redstone_block")
    ctx.setblock(1, 0, 3, "redstone_block")
    ctx.step_ticks(6)

    chest_items = ctx.query_data_get(f"block {chx} {chy} {chz}", "Items")
    disp_out_block = ctx.get_block(3, 0, 3)
    disp_inv = ctx.query_data_get(f"block {dix} {diy} {diz}", "Items")
    ctx.record_check("dropper_into_chest", chest_items, kind="exact")
    ctx.record_check("dispenser_placed_water", disp_out_block, kind="exact")
    ctx.record_check("dispenser_bucket_emptied", disp_inv, kind="exact")


def _sc_contraption_t_flipflop_copper_bulb(ctx: ScenarioContext) -> None:
    """Copper bulb toggles lit state on rising redstone edge and comparator reads lit state as 15."""
    ctx.setblock(2, 0, 0, "copper_bulb[lit=false,powered=false]")
    ctx.setblock(3, 0, 0, "comparator[facing=west,mode=compare]")
    ctx.setblock(4, 0, 0, "redstone_wire")
    ctx.step_ticks(2)
    # Pulse 1 -> lit=true
    ctx.setblock(1, 0, 0, "redstone_block")
    ctx.step_ticks(4)
    ctx.setblock(1, 0, 0, "air")
    ctx.step_ticks(4)
    after_pulse1 = {"bulb": ctx.get_block(2, 0, 0), "out": ctx.get_block(4, 0, 0)}
    # Pulse 2 -> lit=false
    ctx.setblock(1, 0, 0, "redstone_block")
    ctx.step_ticks(4)
    ctx.setblock(1, 0, 0, "air")
    ctx.step_ticks(4)
    after_pulse2 = {"bulb": ctx.get_block(2, 0, 0), "out": ctx.get_block(4, 0, 0)}
    ctx.record_check("after_pulse1", after_pulse1, kind="exact")
    ctx.record_check("after_pulse2", after_pulse2, kind="exact")


def get_scenarios() -> list[Scenario]:
    return [
        Scenario(id="redstone_wire_signal_decay", category="redstone", description="Redstone wire signal strength decay 15..0", run_fn=_sc_redstone_wire_signal_decay),
        Scenario(id="redstone_lever_lamp", category="redstone", description="Lever toggling adjacent redstone_lamp", run_fn=_sc_redstone_lever_and_lamp),
        _make_repeater_delay_scenario(1),
        _make_repeater_delay_scenario(2),
        _make_repeater_delay_scenario(3),
        _make_repeater_delay_scenario(4),
        Scenario(id="redstone_repeater_side_lock", category="redstone", description="Repeater side-locking holds state across input drop", run_fn=_sc_repeater_side_locking),
        Scenario(id="redstone_comparator_modes", category="redstone", description="Comparator compare and subtract modes", run_fn=_sc_comparator_compare_and_subtract),
        Scenario(id="redstone_comparator_container", category="redstone", description="Comparator container fullness signal 0/1/half", run_fn=_sc_comparator_container_fullness),
        Scenario(id="redstone_torch_invert_2t", category="redstone", description="Redstone torch 2-tick inversion delay", run_fn=_sc_redstone_torch_inversion_2t),
        Scenario(id="redstone_torch_burnout", category="redstone", description="Redstone torch burnout after 8 toggles in 60t", run_fn=_sc_redstone_torch_burnout),
        Scenario(id="redstone_observer_2t_pulse", category="redstone", description="Observer 2-tick pulse on front block update", run_fn=_sc_observer_2t_pulse),
        Scenario(id="redstone_piston_push_retract", category="redstone", description="Piston push and sticky piston retract", run_fn=_sc_piston_push_and_retract),
        Scenario(id="redstone_piston_limit_slime", category="redstone", description="12-block push limit and slime block carrying", run_fn=_sc_piston_push_limit_and_slime),
        Scenario(id="redstone_piston_qc", category="redstone", description="Java Edition piston quasi-connectivity (QC)", run_fn=_sc_piston_quasi_connectivity),
        Scenario(id="redstone_hopper_transfer_lock", category="redstone", description="Hopper 8t transfer rate and redstone locking", run_fn=_sc_hopper_transfer_and_lock),
        Scenario(id="redstone_dropper_dispenser", category="redstone", description="Dropper chest push and dispenser water placement", run_fn=_sc_dropper_and_dispenser),
        Scenario(id="redstone_copper_bulb_tff", category="redstone", description="Copper bulb T flip-flop + comparator output", run_fn=_sc_contraption_t_flipflop_copper_bulb),
    ]
