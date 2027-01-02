"""Hand-written behavioral parity scenarios across all 12 vanilla MC 1.21.8 categories."""

from __future__ import annotations

from harness.dsl import Scenario

from .blocks import get_scenarios as get_blocks
from .combat import get_scenarios as get_combat
from .client_view import get_scenarios as get_client_view
from .command_output import get_scenarios as get_command_output
from .command_output_more import get_scenarios as get_command_output_more
from .commands import get_scenarios as get_commands
from .crafting import get_scenarios as get_crafting
from .entities_physics import get_scenarios as get_entities_physics
from .entities import get_scenarios as get_entities
from .fishing import get_scenarios as get_fishing
from .births import get_scenarios as get_births
from .command_blocks import get_scenarios as get_command_blocks
from .pistons import get_scenarios as get_pistons
from .completion import get_scenarios as get_completion
from .components import get_scenarios as get_components
from .winds import get_scenarios as get_winds
from .trials import get_scenarios as get_trials
from .enchants import get_scenarios as get_enchants
from .dragons import get_scenarios as get_dragons
from .habits import get_scenarios as get_habits
from .bundles import get_scenarios as get_bundles
from .deeds import get_scenarios as get_deeds
from .mishaps import get_scenarios as get_mishaps
from .selectors import get_scenarios as get_selectors
from .stats import get_scenarios as get_stats
from .requests import get_scenarios as get_requests
from .illagers import get_scenarios as get_illagers
from .bees import get_scenarios as get_bees
from .wardens import get_scenarios as get_wardens
from .beasts import get_scenarios as get_beasts
from .lying import get_scenarios as get_lying
from .nether import get_scenarios as get_nether
from .flying import get_scenarios as get_flying
from .cheats import get_scenarios as get_cheats
from .rules import get_scenarios as get_rules
from .alone import get_scenarios as get_alone
from .sculk import get_scenarios as get_sculk
from .maps import get_scenarios as get_maps
from .hurting import get_scenarios as get_hurting
from .fluids import get_scenarios as get_fluids
from .books import get_scenarios as get_books
from .item_uses import get_scenarios as get_item_uses
from .inventory import get_scenarios as get_inventory
from .light import get_scenarios as get_light
from .loot import get_scenarios as get_loot
from .machines import get_scenarios as get_machines
from .minecarts import get_scenarios as get_minecarts
from .mob_behavior import get_scenarios as get_mob_behavior
from .mob_physics import get_scenarios as get_mob_physics
from .persistence import get_scenarios as get_persistence
from .portals import get_scenarios as get_portals
from .progress import get_scenarios as get_progress
from .redstone import get_scenarios as get_redstone
from .villagers import get_scenarios as get_villagers
from .gamerules import get_scenarios as get_gamerules
from .item_modifiers import get_scenarios as get_item_modifiers
from .small_things import get_scenarios as get_small_things
from .vitals import get_scenarios as get_vitals
from .weather import get_scenarios as get_weather
from .protection import get_scenarios as get_protection
from .worldgen import get_scenarios as get_worldgen


def get_handwritten_scenarios() -> list[Scenario]:
    out: list[Scenario] = []
    out.extend(get_combat())
    out.extend(get_vitals())
    out.extend(get_inventory())
    out.extend(get_crafting())
    out.extend(get_blocks())
    out.extend(get_redstone())
    out.extend(get_fluids())
    out.extend(get_entities_physics())
    out.extend(get_mob_behavior())
    out.extend(get_worldgen())
    out.extend(get_persistence())
    out.extend(get_commands())
    out.extend(get_command_output())
    out.extend(get_command_output_more())
    out.extend(get_client_view())
    out.extend(get_loot())
    out.extend(get_light())
    out.extend(get_weather())
    out.extend(get_villagers())
    out.extend(get_gamerules())
    out.extend(get_item_modifiers())
    out.extend(get_small_things())
    out.extend(get_mob_physics())
    out.extend(get_machines())
    out.extend(get_minecarts())
    out.extend(get_entities())
    out.extend(get_progress())
    out.extend(get_portals())
    out.extend(get_fishing())
    out.extend(get_births())
    out.extend(get_command_blocks())
    out.extend(get_pistons())
    out.extend(get_completion())
    out.extend(get_stats())
    out.extend(get_requests())
    out.extend(get_hurting())
    out.extend(get_maps())
    out.extend(get_bees())
    out.extend(get_wardens())
    out.extend(get_beasts())
    out.extend(get_lying())
    out.extend(get_nether())
    out.extend(get_flying())
    out.extend(get_cheats())
    out.extend(get_components())
    out.extend(get_winds())
    out.extend(get_trials())
    out.extend(get_enchants())
    out.extend(get_dragons())
    out.extend(get_habits())
    out.extend(get_bundles())
    out.extend(get_deeds())
    out.extend(get_mishaps())
    out.extend(get_selectors())
    out.extend(get_sculk())
    out.extend(get_illagers())
    out.extend(get_protection())
    out.extend(get_books())
    out.extend(get_item_uses())
    out.extend(get_rules())
    out.extend(get_alone())
    return out
