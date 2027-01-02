"""Books that players write and sign, and reading them on a lectern."""

from __future__ import annotations

from harness.dsl import Scenario, ScenarioContext

PAGES = ["First page", 'With "quotes", \\ and {"text":"no json"}', "", "Árvíz\nsecond line", "Last"]
# Paper throws out who edits books more than once a second.
PAUSE = 22


def _give(ctx: ScenarioContext, item: str) -> None:
    ctx.ask("clear OracleA")
    ctx.ask(f"give OracleA {item}")
    ctx.bot.send_set_held_slot(0)
    ctx.ticks(PAUSE)


def _writing(ctx: ScenarioContext) -> None:
    ask, bot = ctx.ask, ctx.bot

    def edit(name: str, slot: int, pages: list[str], title: str | None = None) -> None:
        bot.send_edit_book(slot, pages, title)
        ctx.ticks(PAUSE)
        ctx.record_check(f"{name}_saved", ask("data get entity OracleA Inventory"))
        ctx.record_check(f"{name}_sent", ctx.snapshot_inventory())

    _give(ctx, "writable_book")
    edit("write", 0, PAGES)
    edit("rewrite", 0, PAGES[:2])
    edit("empty", 0, [])
    edit("sign", 0, PAGES, 'A "title"')
    edit("signed_already", 0, ["other"], "other")
    _give(ctx, 'writable_book[custom_name="Diary",lore=["a"],writable_book_content={pages:["old"]}]')
    edit("sign_named", 0, ["new"], "T" * 32)
    _give(ctx, "writable_book")
    edit("sign_nothing", 0, [], "Nothing")
    _give(ctx, "writable_book")
    edit("other_slot", 1, ["a"])
    edit("slot_outside", 9, ["a"])
    _give(ctx, 'stick[writable_book_content={pages:["a"]}]')
    edit("stick_write", 0, ["b"])
    edit("stick_sign", 0, ["c"], "Stick")
    _give(ctx, "writable_book[!writable_book_content]")
    edit("not_writable", 0, ["b"])
    ask("clear OracleA")
    ask("item replace entity OracleA weapon.offhand with writable_book")
    ctx.ticks(PAUSE)
    edit("offhand", 40, ["left"], "Left")
    ctx.record_check("offhand_item", ask("data get entity OracleA equipment.offhand"))


def _lectern(ctx: ScenarioContext) -> None:
    ask, bot = ctx.ask, ctx.bot
    ask("gamemode survival OracleA")
    x, y, z = ctx.abs_pos(2, 0, 2)
    ask(f"setblock {x + 1} {y} {z} comparator[facing=west]")
    at = f"{x} {y} {z}"

    def look(name: str) -> None:
        ctx.ticks(6)
        ctx.record_check(name, [
            ask(f"data get block {at} Page"),
            ask(f"data get block {x + 1} {y} {z} OutputSignal"),
            ask(f"execute if block {at} lectern[has_book=true]"),
            bot.container_properties.get(0) if bot.open_window_id else None,
        ])

    def turn(name: str, button: int) -> None:
        bot.send_container_button_click(bot.open_window_id, button)
        look(name)

    def put(name: str, pages: list[str], title: str | None) -> None:
        ask(f"setblock {at} air")
        ask(f"setblock {at} lectern[facing=north]")
        look(f"{name}_no_book")
        _give(ctx, "writable_book")
        bot.send_edit_book(0, pages, title)
        ctx.ticks(PAUSE)
        bot.send_place(x, y, z, 1)
        look(f"{name}_put")
        ctx.record_check(f"{name}_book", ask(f"data get block {at} Book"))
        bot.send_place(x, y, z, 1)
        bot.drain_until(lambda c: c.open_window_id != 0)
        look(f"{name}_open")

    put("signed", PAGES, "Title")
    for i in range(5):
        turn(f"signed_next_{i}", 2)
    for i in range(2):
        turn(f"signed_back_{i}", 1)
    for page in (0, 3, 50):
        turn(f"signed_jump_{page}", 100 + page)
    bot.send_container_button_click(bot.open_window_id, 3)
    look("signed_taken")
    ctx.record_check("signed_taken_book", ask("data get entity OracleA Inventory"))
    # The next book starts at its first page.
    bot.send_place(x, y, z, 1)
    look("signed_put_again")

    put("unsigned", PAGES[:3], None)
    turn("unsigned_next", 2)
    turn("unsigned_back", 1)
    bot.send_container_close(bot.open_window_id)
    put("one_page", ["a"], "One")
    turn("one_page_next", 2)
    bot.send_container_close(bot.open_window_id)
    put("no_pages", [], "None")
    turn("no_pages_next", 2)
    bot.send_container_close(bot.open_window_id)

    book = '{id:"minecraft:written_book",count:1,components:{"minecraft:written_book_content":{title:"a",author:"b",pages:["1","2","3"]}}}'
    for page in (1, 9, -4):
        ask(f"setblock {at} air")
        ask(f"setblock {at} lectern[has_book=true]{{Book:{book},Page:{page}}}")
        look(f"command_{page}")


def get_scenarios() -> list[Scenario]:
    def make(name: str, what: str, run: object) -> Scenario:
        return Scenario(id=f"book_{name}", category="books", description=what, run_fn=run, use_tick_freeze=False)

    return [
        make("writing", "Writing and signing books", _writing),
        make("lectern", "Turning the pages of a book on a lectern", _lectern),
    ]
