//! All commands, as a table.

use crate::calc::calc;
use crate::select::{KINDS, Kind, Selection, add, height};
use crate::state::{Cx, UNLIMITED, We, plural, time};
use crate::tools::{self, BRUSHES, Brush, Tool};
use crate::walk;
use crate::words::{self, Args, Word, number, radii};
use atomic_sdk::edit::{Action, Coordinates, Edited, Region, Session, check_mask};
use atomic_sdk::prelude::*;
use atomic_sdk::{Registry, fail};
use std::rc::Rc;

pub struct Cmd {
    /// The first one is its name.
    names: &'static [&'static str],
    permission: &'static str,
    usage: &'static str,
    /// Letters after `-`. Those with a word behind them have a `:`.
    flags: &'static str,
    words: &'static [Word],
    about: &'static str,
    run: fn(&Cx) -> Result<()>,
}

const fn cmd(
    names: &'static [&'static str],
    permission: &'static str,
    usage: &'static str,
    flags: &'static str,
    words: &'static [Word],
    about: &'static str,
    run: fn(&Cx) -> Result<()>,
) -> Cmd {
    Cmd { names, permission, usage, flags, words, about, run }
}

use Word::{Any, Biome, Direction as Dir, Entity, Feature, Mask, Number as Num, One, Pattern as Pat, Player as Who};

const TOOLS: &[&str] = &[
    "selwand",
    "farwand",
    "navwand",
    "tree",
    "repl",
    "cycler",
    "floodfill",
    "deltree",
    "lrbuild",
    "stacker",
    "info",
    "none",
];
const SCHEMATICS: &[&str] = &["save", "load", "list", "delete"];
const SHAPES: &[&str] = &["cuboid", "extend", "poly", "ellipsoid", "sphere", "cyl", "convex", "fuzzy"];

pub const COMMANDS: &[Cmd] = &[
    // Selections
    cmd(&["/wand"], "worldedit.wand", "[-n]", "n", &[], "Get the wand that selects", wand),
    cmd(&["toggleeditwand"], "worldedit.wand", "", "", &[], "Turn the wand off or on", |cx| {
        let off = cx.with(|u| {
            u.no_wand = !u.no_wand;
            u.no_wand
        });
        cx.tell(if off { "The wand is an ordinary item now" } else { "The wand selects again" });
        Ok(())
    }),
    cmd(&["/pos1", "/1"], "worldedit.selection.pos", "[x,y,z]", "", &[Any], "First position", |cx| position(cx, true)),
    cmd(&["/pos2", "/2"], "worldedit.selection.pos", "[x,y,z]", "", &[Any], "Second position", |cx| {
        position(cx, false)
    }),
    cmd(&["/hpos1"], "worldedit.selection.hpos", "", "", &[], "First position where you look", |cx| {
        look_position(cx, true)
    }),
    cmd(&["/hpos2"], "worldedit.selection.hpos", "", "", &[], "Second position where you look", |cx| {
        look_position(cx, false)
    }),
    cmd(
        &["/chunk"],
        "worldedit.selection.chunk",
        "[x,z] [-s]",
        "s",
        &[Any],
        "Select your chunk, or with -s all chunks of the selection",
        chunk,
    ),
    cmd(
        &["/sel", "/desel", "/deselect"],
        "worldedit.selection.sel",
        "[kind]",
        "",
        &[One(SHAPES)],
        "Begin another kind of selection",
        sel,
    ),
    cmd(
        &["/expand"],
        "worldedit.selection.expand",
        "<blocks|vert> [back] [directions]",
        "",
        &[Num, Dir, Dir],
        "Make the selection larger",
        |cx| {
            if matches!(cx.args.get(0), Some("vert" | "vertical")) {
                return cx.select(|s| {
                    let ((low, high), (a, b)) = (height(s.space.dimension), s.corners());
                    s.grow([0, low - a.y, 0], [0, high - b.y, 0])
                });
            }
            stretch(cx, 1)
        },
    ),
    cmd(
        &["/contract"],
        "worldedit.selection.contract",
        "<blocks> [back] [directions]",
        "",
        &[Num, Dir, Dir],
        "Make the selection smaller",
        |cx| stretch(cx, -1),
    ),
    cmd(
        &["/shift"],
        "worldedit.selection.shift",
        "<blocks> [directions]",
        "",
        &[Num, Dir],
        "Move the selection",
        |cx| {
            let n: i32 = number(cx.args.need(0, "number of blocks")?)?;
            let steps = directions(cx, 1)?;
            cx.select(|s| steps.iter().try_for_each(|d| s.shift(times(*d, n))))
        },
    ),
    cmd(
        &["/outset"],
        "worldedit.selection.outset",
        "<blocks> [-h] [-v]",
        "hv",
        &[Num],
        "Larger on all sides. -h only sideways, -v only up and down",
        |cx| inset(cx, 1),
    ),
    cmd(
        &["/inset"],
        "worldedit.selection.inset",
        "<blocks> [-h] [-v]",
        "hv",
        &[Num],
        "Smaller on all sides. -h only sideways, -v only up and down",
        |cx| inset(cx, -1),
    ),
    cmd(&["/trim"], "worldedit.selection.trim", "[mask]", "", &[Mask], "Shrink the selection to what is in it", |cx| {
        let mask = cx.args.get(0).unwrap_or("#existing").to_string();
        let space = cx.space()?;
        cx.edit_then(Some(cx.region()?), Action::Count { mask }, None, move |cx, done| match (done.from, done.to) {
            (Some(a), Some(b)) if done.changed > 0 => {
                cx.with(|u| u.selection = Selection::cuboid(space, a, b));
                cx.tell(format!("The selection goes from {} {} {} to {} {} {} now", a.x, a.y, a.z, b.x, b.y, b.z));
            }
            _ => cx.error("There is nothing like that in the selection"),
        })
    }),
    cmd(
        &["/size"],
        "worldedit.selection.size",
        "[-c]",
        "c",
        &[],
        "How large the selection is, or with -c the clipboard",
        size,
    ),
    cmd(&["/count"], "worldedit.analysis.count", "<mask>", "m:", &[Mask], "Count blocks", |cx| {
        let mask = cx.args.need(0, "mask")?.to_string();
        cx.edit_then(Some(cx.region()?), Action::Count { mask }, None, |cx, done| {
            cx.tell(plural(done.changed, "block"))
        })
    }),
    cmd(
        &["/distr"],
        "worldedit.analysis.distr",
        "[-d]",
        "dm:",
        &[],
        "Which blocks there are. -d tells states apart",
        |cx| {
            cx.edit_then(Some(cx.region()?), Action::Distribution { states: cx.args.has('d') }, None, |cx, done| {
                let all: u64 = done.blocks.iter().map(|b| b.1).sum();
                cx.tell(plural(all, "block"));
                for (block, n) in done.blocks.iter().take(30) {
                    let share = *n as f64 * 100.0 / all.max(1) as f64;
                    cx.player.tell(
                        Text::new(format!("{share:7.3}% ")).gold().append(Text::new(format!("{} {n}", block.0)).gray()),
                    );
                }
                if done.blocks.len() > 30 {
                    cx.tell(format!("and {} more", done.blocks.len() - 30));
                }
            })
        },
    ),
    // Regions
    cmd(&["/set"], "worldedit.region.set", "<pattern>", "m:", &[Pat], "Set all blocks", |cx| {
        cx.edit(cx.region()?, Action::set(cx.pattern(0)?))
    }),
    cmd(
        &["/replace", "/re", "/rep"],
        "worldedit.region.replace",
        "[mask] <pattern>",
        "m:",
        &[Mask, Pat],
        "Replace blocks, all but air without a mask",
        |cx| {
            let from = cx.args.get(1).and(cx.args.get(0)).map(String::from);
            let to = cx.pattern(usize::from(from.is_some()))?;
            cx.edit(cx.region()?, Action::Replace { from, to })
        },
    ),
    cmd(
        &["/overlay"],
        "worldedit.region.overlay",
        "<pattern>",
        "m:",
        &[Pat],
        "Put blocks on top of the ground",
        |cx| cx.edit(cx.region()?, Action::Overlay { pattern: cx.pattern(0)? }),
    ),
    cmd(&["/lay"], "worldedit.region.overlay", "<pattern>", "m:", &[Pat], "Change the uppermost blocks", |cx| {
        cx.edit(cx.region()?, Action::Lay { pattern: cx.pattern(0)? })
    }),
    cmd(&["/walls"], "worldedit.region.walls", "<pattern>", "m:", &[Pat], "Build the four sides", |cx| {
        cx.edit(cx.region()?, Action::Walls { pattern: cx.pattern(0)? })
    }),
    cmd(
        &["/faces", "/outline"],
        "worldedit.region.faces",
        "<pattern>",
        "m:",
        &[Pat],
        "Build walls, ceiling and floor",
        |cx| cx.edit(cx.region()?, Action::Faces { pattern: cx.pattern(0)? }),
    ),
    cmd(&["/center", "/middle"], "worldedit.region.center", "<pattern>", "m:", &[Pat], "Set the middle", |cx| {
        cx.edit(cx.region()?, Action::Center { pattern: cx.pattern(0)? })
    }),
    cmd(
        &["/naturalize"],
        "worldedit.region.naturalize",
        "",
        "m:",
        &[],
        "Grass, three layers of dirt, then stone",
        |cx| cx.edit(cx.region()?, Action::Naturalize),
    ),
    cmd(
        &["/hollow"],
        "worldedit.region.hollow",
        "[thickness] [pattern]",
        "m:",
        &[Num, Pat],
        "Leave only a shell of what is there",
        |cx| {
            cx.edit(
                cx.region()?,
                Action::Hollow { thickness: cx.args.number(0, 1)?, pattern: cx.pattern_or(1, "air")? },
            )
        },
    ),
    cmd(
        &["/line"],
        "worldedit.region.line",
        "<pattern> [radius] [-h]",
        "hm:",
        &[Pat, Num],
        "From one corner to the other",
        |cx| line(cx, false),
    ),
    cmd(
        &["/curve", "/spline"],
        "worldedit.region.curve",
        "<pattern> [radius] [-h]",
        "hm:",
        &[Pat, Num],
        "Through the points of a convex selection",
        |cx| line(cx, true),
    ),
    cmd(
        &["/smooth"],
        "worldedit.region.smooth",
        "[iterations] [mask]",
        "m:",
        &[Num, Mask],
        "Even the ground out",
        |cx| {
            let ground = cx.args.get(1).map(String::from);
            cx.edit(cx.region()?, Action::Smooth { iterations: cx.args.number(0, 1)?, ground })
        },
    ),
    cmd(
        &["/move"],
        "worldedit.region.move",
        "[blocks] [direction] [leave] [-s] [-a] [-e] [-b]",
        "saebm:",
        &[Num, Dir, Pat],
        "Move the selection's blocks. -s takes the selection along, -a leaves air out, -e entities, -b biomes",
        shove,
    ),
    cmd(
        &["/stack"],
        "worldedit.region.stack",
        "[times] [direction] [-s] [-a] [-e] [-b] [-r]",
        "saebrm:",
        &[Num, Dir],
        "Repeat the selection. -r counts blocks rather than its size",
        stack,
    ),
    cmd(&["/regen"], "worldedit.regen", "[seed] [-b]", "bm:", &[Num], "As the world was made. -b also biomes", |cx| {
        let seed = cx.args.get(0).map(number).transpose()?;
        cx.edit(cx.region()?, Action::Regenerate { seed, biomes: cx.args.has('b') })
    }),
    cmd(
        &["/deform"],
        "worldedit.region.deform",
        "<formula> [-r] [-c] [-o]",
        "rcom:",
        &[Any],
        "Move blocks with a formula such as y-=0.2*sin(x*5)",
        |cx| cx.edit(cx.region()?, Action::Deform { formula: formula(cx, 0)?, coordinates: coordinates(cx)? }),
    ),
    cmd(
        &["/fall"],
        "worldedit.region.fall",
        "[pattern] [-i]",
        "im:",
        &[Pat],
        "Let blocks fall. -i keeps them in the selection",
        |cx| {
            let leave = cx.args.get(0).map(|_| cx.pattern(0)).transpose()?;
            cx.edit(cx.region()?, Action::Fall { within: cx.args.has('i'), leave })
        },
    ),
    cmd(&["/forest"], "worldedit.region.forest", "[kind] [density]", "m:", &[Feature, Num], "Plant trees", |cx| {
        cx.edit(
            cx.region()?,
            Action::Forest { kind: cx.args.get(0).unwrap_or("oak").into(), density: cx.args.number(1, 5.0)? },
        )
    }),
    cmd(&["/flora"], "worldedit.region.flora", "[density]", "m:", &[Num], "Plant grass and flowers", |cx| {
        cx.edit(cx.region()?, Action::Flora { density: cx.args.number(0, 5.0)? })
    }),
    cmd(
        &["/setbiome"],
        "worldedit.biome.set",
        "<biome> [-p]",
        "pm:",
        &[Biome],
        "Set the biome, or with -p only where you stand",
        |cx| {
            let action = Action::SetBiome { biome: cx.args.need(0, "biome")?.into() };
            let here = cx.info()?.position.block();
            cx.edit(if cx.args.has('p') { Region::cuboid(here, here) } else { cx.region()? }, action)
        },
    ),
    // Generation
    cmd(
        &["/generate", "/gen", "/g"],
        "worldedit.generation.shape",
        "<pattern> <formula> [-h] [-r] [-c] [-o]",
        "hrcom:",
        &[Pat, Any],
        "Blocks where a formula is above 0",
        |cx| {
            let (formula, pattern) = (formula(cx, 1)?, cx.pattern(0)?);
            cx.edit(
                cx.region()?,
                Action::Generate { formula, pattern, coordinates: coordinates(cx)?, hollow: cx.args.has('h') },
            )
        },
    ),
    cmd(
        &["/generatebiome", "/genbiome", "/gb"],
        "worldedit.generation.shape.biome",
        "<biome> <formula> [-h] [-r] [-c] [-o]",
        "hrcom:",
        &[Biome, Any],
        "A biome where a formula is above 0",
        |cx| {
            let (formula, biome) = (formula(cx, 1)?, cx.args.need(0, "biome")?.to_string());
            cx.edit(
                cx.region()?,
                Action::GenerateBiome { formula, biome, coordinates: coordinates(cx)?, hollow: cx.args.has('h') },
            )
        },
    ),
    cmd(
        &["/sphere"],
        "worldedit.generation.sphere",
        "<pattern> <radius> [-r] [-h]",
        "rhm:",
        &[Pat, Num],
        "A ball. -r puts it on the ground, -h leaves it empty",
        |cx| sphere(cx, cx.args.has('h')),
    ),
    cmd(
        &["/hsphere"],
        "worldedit.generation.sphere",
        "<pattern> <radius> [-r]",
        "rm:",
        &[Pat, Num],
        "An empty ball",
        |cx| sphere(cx, true),
    ),
    cmd(
        &["/cyl"],
        "worldedit.generation.cylinder",
        "<pattern> <radius> [height] [-h]",
        "hm:",
        &[Pat, Num, Num],
        "A cylinder",
        |cx| cylinder(cx, cx.args.has('h')),
    ),
    cmd(
        &["/hcyl"],
        "worldedit.generation.cylinder",
        "<pattern> <radius> [height]",
        "m:",
        &[Pat, Num, Num],
        "A tube",
        |cx| cylinder(cx, true),
    ),
    cmd(
        &["/cone"],
        "worldedit.generation.cone",
        "<pattern> <radius> [height] [-h]",
        "hm:",
        &[Pat, Num, Num],
        "A cone",
        |cx| {
            let [rx, rz] = radius_of(cx, 1)?;
            let h: i32 = cx.args.number::<i32>(2, rx.max(rz) as i32)?.clamp(1, 384);
            let (at, x, z) = (cx.here()?, rx as i32, rz as i32);
            let region = Region::cuboid(add(at, [-x, 0, -z]), add(at, [x, h - 1, z]));
            let formula = "(1-y)/2-sqrt(x*x+z*z)+0.02".into();
            cx.edit(
                region,
                Action::Generate {
                    formula,
                    pattern: cx.pattern(0)?,
                    coordinates: Coordinates::Unit,
                    hollow: cx.args.has('h'),
                },
            )
        },
    ),
    cmd(
        &["/pyramid"],
        "worldedit.generation.pyramid",
        "<pattern> <size> [-h]",
        "hm:",
        &[Pat, Num],
        "A pyramid",
        |cx| pyramid(cx, cx.args.has('h')),
    ),
    cmd(
        &["/hpyramid"],
        "worldedit.generation.pyramid",
        "<pattern> <size>",
        "m:",
        &[Pat, Num],
        "An empty pyramid",
        |cx| pyramid(cx, true),
    ),
    cmd(
        &["/feature"],
        "worldedit.generation.feature",
        "<kind>",
        "m:",
        &[Feature],
        "A tree or anything else the game grows",
        |cx| cx.edit(None, Action::Plant { at: cx.here()?, kind: cx.args.need(0, "kind")?.into() }),
    ),
    cmd(
        &["forestgen"],
        "worldedit.generation.forest",
        "[size] [kind] [density]",
        "m:",
        &[Num, Feature, Num],
        "A forest around you",
        |cx| {
            let action =
                Action::Forest { kind: cx.args.get(1).unwrap_or("oak").into(), density: cx.args.number(2, 5.0)? };
            cx.edit(around(cx, 0, 10.0, 16)?, action)
        },
    ),
    cmd(
        &["pumpkins"],
        "worldedit.generation.pumpkins",
        "[size] [density]",
        "m:",
        &[Num, Num],
        "Pumpkin patches around you",
        |cx| cx.edit(around(cx, 0, 10.0, 16)?, Action::Pumpkins { density: cx.args.number(1, 2.0)? }),
    ),
    cmd(&["/caves"], "worldedit.generation.caves", "[size] [chance]", "m:", &[Num, Num], "Dig caves", |cx| {
        cx.edit(cx.region()?, Action::Caves { size: cx.args.number(0, 8)?, chance: cx.args.number(1, 7.0)? })
    }),
    cmd(&["/ores"], "worldedit.generation.ore", "[material]", "m:", &[Mask], "Every ore of the overworld", |cx| {
        cx.edit(cx.region()?, Action::Ores { material: cx.args.get(0).unwrap_or("stone,deepslate").into() })
    }),
    cmd(
        &["/ore"],
        "worldedit.generation.ore",
        "<material> <pattern> <size> <veins> <min_y> <max_y>",
        "m:",
        &[Mask, Pat, Num, Num, Num, Num],
        "Veins of one ore",
        |cx| {
            let a = &cx.args;
            let n = |i, what| a.need(i, what).and_then(number::<i32>);
            cx.edit(
                cx.region()?,
                Action::Ore {
                    material: a.need(0, "material")?.into(),
                    pattern: cx.pattern(1)?,
                    size: n(2, "size")?.max(1) as u32,
                    count: n(3, "number of veins")?.max(0) as u32,
                    min_y: n(4, "lowest y")?,
                    max_y: n(5, "highest y")?,
                },
            )
        },
    ),
    // Clipboard
    cmd(
        &["/copy", "/lazycopy"],
        "worldedit.clipboard.copy",
        "[-e] [-b]",
        "ebm:",
        &[],
        "Copy the selection. -e entities, -b biomes, -m only some blocks",
        |cx| {
            let action = Action::Copy {
                origin: cx.here()?,
                only: cx.args.value('m'),
                entities: cx.args.has('e'),
                biomes: cx.args.has('b'),
            };
            plain(cx, Some(cx.region()?), action, |cx, done| {
                cx.tell(format!("{} copied in {}", plural(done.changed, "block"), time(&done)))
            })
        },
    ),
    cmd(
        &["/cut", "/lazycut"],
        "worldedit.clipboard.cut",
        "[leave] [-e] [-b]",
        "ebm:",
        &[Pat],
        "Cut the selection out",
        |cx| {
            let leave = cx.args.get(0).map(|_| cx.pattern(0)).transpose()?;
            let (only, entities, biomes) = (cx.args.value('m'), cx.args.has('e'), cx.args.has('b'));
            plain(
                cx,
                Some(cx.region()?),
                Action::Cut { origin: cx.here()?, leave, only, entities, biomes },
                |cx, done| cx.tell(format!("{} cut in {}", plural(done.changed, "block"), time(&done))),
            )
        },
    ),
    cmd(
        &["/paste", "/p", "/pa", "/place"],
        "worldedit.clipboard.paste",
        "[-a] [-o] [-s] [-n] [-e] [-b]",
        "aosnebm:",
        &[],
        "Paste. -a without air, -o where it was, -s selects it, -n only selects, -e entities, -b biomes",
        paste,
    ),
    cmd(&["/rotate"], "worldedit.clipboard.rotate", "<y> [x] [z]", "", &[Num, Num, Num], "Turn the clipboard", |cx| {
        let n = |i| cx.args.number::<i32>(i, 0);
        if cx.args.words.is_empty() {
            return fail("How far? 90, 180 or 270");
        }
        plain(cx, None, Action::Rotate { y: n(0)?, x: n(1)?, z: n(2)? }, |cx, _| cx.tell("The clipboard is turned"))
    }),
    cmd(&["/flip"], "worldedit.clipboard.flip", "[direction]", "", &[Dir], "Mirror the clipboard", |cx| {
        let d = cx.direction(0, false)?;
        let axis = ["x", "y", "z"][d.iter().position(|v| *v != 0).unwrap_or(0)].to_string();
        plain(cx, None, Action::Flip { axis }, |cx, _| cx.tell("The clipboard is mirrored"))
    }),
    cmd(&["clearclipboard"], "worldedit.clipboard.clear", "", "", &[], "Empty the clipboard", |cx| {
        plain(cx, None, Action::ClearClipboard, |cx, _| cx.tell("The clipboard is empty"))
    }),
    cmd(
        &["/schematic", "/schem", "schematic", "schem"],
        "worldedit.clipboard.schematic",
        "<save|load|list|delete> [name] [-f]",
        "f",
        &[One(SCHEMATICS), Any],
        "Files in schematics/. -f saves over an old one",
        schematic,
    ),
    // History
    cmd(&["/undo", "undo"], "worldedit.history.undo", "[times] [player]", "", &[Num, Who], "Take edits back", |cx| {
        history(cx, true)
    }),
    cmd(&["/redo", "redo"], "worldedit.history.redo", "[times] [player]", "", &[Num, Who], "Do them again", |cx| {
        history(cx, false)
    }),
    cmd(&["/clearhistory", "clearhistory"], "worldedit.history.clear", "", "", &[], "Forget your edits", |cx| {
        plain(cx, None, Action::ClearHistory, |cx, _| cx.tell("Your edits are final now"))
    }),
    // Around the player
    cmd(&["/fill"], "worldedit.fill", "<pattern> <radius> [depth]", "m:", &[Pat, Num, Num], "Fill a hole", |cx| {
        fill(cx, false)
    }),
    cmd(
        &["/fillr"],
        "worldedit.fill.recursive",
        "<pattern> <radius> [depth]",
        "m:",
        &[Pat, Num, Num],
        "Fill a hole into every corner",
        |cx| fill(cx, true),
    ),
    cmd(
        &["/drain"],
        "worldedit.drain",
        "<radius> [-w]",
        "wm:",
        &[Num],
        "Drain water and lava. -w also dries wet blocks",
        |cx| {
            cx.args.need(0, "radius")?;
            cx.edit(None, Action::Drain { at: cx.here()?, radius: cx.radius(0, 0.0)?, waterlogged: cx.args.has('w') })
        },
    ),
    cmd(&["fixwater", "/fixwater"], "worldedit.fixwater", "<radius>", "m:", &[Num], "Make water still", |cx| {
        still(cx, "water")
    }),
    cmd(&["fixlava", "/fixlava"], "worldedit.fixlava", "<radius>", "m:", &[Num], "Make lava still", |cx| {
        still(cx, "lava")
    }),
    cmd(
        &["removeabove", "/removeabove"],
        "worldedit.removeabove",
        "[size] [height]",
        "m:",
        &[Num, Num],
        "Take blocks above you away",
        |cx| {
            let (at, top) = (cx.here()?, height(cx.info()?.position.dimension).1);
            square(cx, at.y, cx.args.number::<i32>(1, 384)?.saturating_add(at.y - 1).min(top))
        },
    ),
    cmd(
        &["removebelow", "/removebelow"],
        "worldedit.removebelow",
        "[size] [height]",
        "m:",
        &[Num, Num],
        "Take blocks below you away",
        |cx| {
            let (at, low) = (cx.here()?, height(cx.info()?.position.dimension).0);
            square(cx, at.y.saturating_sub(cx.args.number(1, 384)?).max(low), at.y - 1)
        },
    ),
    cmd(
        &["removenear", "/removenear"],
        "worldedit.removenear",
        "<mask> [radius]",
        "m:",
        &[Mask, Num],
        "Take some blocks around you away",
        |cx| {
            let from = cx.args.need(0, "mask")?.to_string();
            cx.edit(near(cx, cx.radius(1, 50.0)?)?, Action::replace(from, "air"))
        },
    ),
    cmd(
        &["replacenear", "/replacenear"],
        "worldedit.replacenear",
        "<radius> [mask] <pattern>",
        "m:",
        &[Num, Mask, Pat],
        "Replace blocks around you",
        |cx| {
            cx.args.need(0, "radius")?;
            let from = cx.args.get(2).and(cx.args.get(1)).map(String::from);
            let to = cx.pattern(1 + usize::from(from.is_some()))?;
            cx.edit(near(cx, cx.radius(0, 5.0)?)?, Action::Replace { from, to })
        },
    ),
    cmd(
        &["snow", "/snow"],
        "worldedit.snow",
        "[radius] [height] [-s]",
        "sm:",
        &[Num, Num],
        "Let it snow. -s stacks it",
        |cx| cx.edit(around(cx, 0, 10.0, cx.args.number(1, 384)?)?, Action::Snow { layers: cx.args.has('s') }),
    ),
    cmd(&["thaw", "/thaw"], "worldedit.thaw", "[radius] [height]", "m:", &[Num, Num], "Melt snow and ice", |cx| {
        cx.edit(around(cx, 0, 10.0, cx.args.number(1, 384)?)?, Action::Thaw)
    }),
    cmd(&["green", "/green"], "worldedit.green", "[radius] [height]", "m:", &[Num, Num], "Dirt becomes grass", |cx| {
        cx.edit(around(cx, 0, 10.0, cx.args.number(1, 384)?)?, Action::Green)
    }),
    cmd(
        &["extinguish", "ext", "/ext", "ex", "/ex"],
        "worldedit.extinguish",
        "[radius]",
        "m:",
        &[Num],
        "Put fire out",
        |cx| cx.edit(near(cx, cx.radius(0, 40.0)?)?, Action::replace("fire,soul_fire", "air")),
    ),
    cmd(
        &["butcher"],
        "worldedit.butcher",
        "[radius] [-a] [-p] [-n] [-g] [-t] [-f] [-r]",
        "apngtfrbw",
        &[Num],
        "Take monsters away. -a animals, -p pets, -n villagers, -g golems, -b ambient, -w water, -t with names, -r armor stands, -f all",
        butcher,
    ),
    cmd(
        &["remove", "rem", "rement"],
        "worldedit.remove",
        "<kind> <radius>",
        "",
        &[Entity, Num],
        "Take things away such as items, arrows, boats, minecarts, tnt, xp, paintings, itemframes or armorstands",
        remove,
    ),
    cmd(
        &["/calculate", "/calc", "/eval", "/solve"],
        "worldedit.calc",
        "<formula>",
        "",
        &[Any],
        "Work something out",
        |cx| {
            let text = cx.args.rest(0);
            cx.tell(format!("{text} = {}", calc(&text)?));
            Ok(())
        },
    ),
    // Biomes
    cmd(&["biomelist", "biomels"], "worldedit.biome.list", "", "", &[], "All biomes", |cx| {
        cx.tell(server::names(Registry::Biome).join(", "));
        Ok(())
    }),
    cmd(
        &["biomeinfo"],
        "worldedit.biome.info",
        "[-t] [-p]",
        "tp",
        &[],
        "The biomes of the selection, with -p yours, with -t where you look",
        |cx| {
            let at = if cx.args.has('t') { sight(cx)? } else { cx.info()?.position.block() };
            let region = if cx.args.has('t') || cx.args.has('p') { Region::cuboid(at, at) } else { cx.region()? };
            plain(cx, Some(region), Action::Biomes, |cx, done| cx.tell(format!("Biomes: {}", done.names.join(", "))))
        },
    ),
    // Getting around
    cmd(&["unstuck", "/unstuck"], "worldedit.navigation.unstuck", "", "", &[], "Out of blocks", walk::unstuck),
    cmd(
        &["ascend", "asc", "/ascend", "/asc"],
        "worldedit.navigation.ascend",
        "[levels]",
        "",
        &[Num],
        "Up a floor",
        |cx| walk::levels(cx, cx.args.number(0, 1)?, true),
    ),
    cmd(
        &["descend", "desc", "/descend", "/desc"],
        "worldedit.navigation.descend",
        "[levels]",
        "",
        &[Num],
        "Down a floor",
        |cx| walk::levels(cx, cx.args.number(0, 1)?, false),
    ),
    cmd(
        &["ceil", "/ceil", "/ceiling"],
        "worldedit.navigation.ceiling",
        "[clearance] [-f] [-g]",
        "fg",
        &[Num],
        "To the ceiling. -f flies there, -g stands on glass",
        |cx| walk::ceiling(cx, cx.args.number(0, 0)?),
    ),
    cmd(&["thru", "/thru"], "worldedit.navigation.thru", "", "", &[], "Through the wall", |cx| {
        walk::through(cx, 6.0)?;
        cx.tell("You are on the other side");
        Ok(())
    }),
    cmd(
        &["jumpto", "j", "/jumpto", "/j"],
        "worldedit.navigation.jumpto",
        "[x,y,z]",
        "",
        &[Any],
        "Where you look, or to a place",
        |cx| {
            match cx.args.get(0) {
                Some(at) => walk::go_up(cx, read_pos(at)?)?,
                None => walk::jump_to(cx, cx.we.config.range)?,
            }
            cx.tell("There you are");
            Ok(())
        },
    ),
    cmd(
        &["up", "/up"],
        "worldedit.navigation.up",
        "<blocks> [-f] [-g]",
        "fg",
        &[Num],
        "Up. -f flies there, -g stands on glass",
        |cx| walk::up(cx, number(cx.args.need(0, "number of blocks")?)?),
    ),
    // Tools
    cmd(
        &["tool", "t"],
        "worldedit.tool",
        "<name> [arguments]",
        "",
        &[One(TOOLS), Pat, Pat],
        "Bind a tool to the item in your hand",
        |cx| {
            let mut cx = cx.clone();
            let name = cx.args.need(0, "name of a tool")?.to_string();
            cx.args.words.remove(0);
            let item = tools::held(&cx)?;
            if name == "none" {
                tools::unbind(&cx, &item);
                cx.tell("The item is an ordinary one again");
                return Ok(());
            }
            let (tool, about) = tools::new_tool(&cx, &name)?;
            cx.with(|u| u.tools.insert(item, tool));
            cx.tell(about);
            Ok(())
        },
    ),
    cmd(
        &["superpickaxe", "sp", "pickaxe"],
        "worldedit.superpickaxe",
        "[off|single|area|recursive] [radius]",
        "",
        &[One(&["off", "single", "area", "recursive"]), Num],
        "Break blocks with one click",
        |cx| {
            let kind = tools::read_pickaxe(cx)?;
            cx.with(|u| u.pickaxe = kind);
            cx.tell(if kind.is_some() {
                "Your pickaxes are super now"
            } else {
                "Your pickaxes are ordinary ones again"
            });
            Ok(())
        },
    ),
    cmd(&["mask"], "worldedit.brush.options.mask", "[mask]", "", &[Mask], "The mask of the brush in your hand", |cx| {
        let mask = own_mask(cx)?;
        brush(cx, |b| b.mask = mask)
    }),
    cmd(
        &["material", "mat"],
        "worldedit.brush.options.material",
        "<pattern>",
        "",
        &[Pat],
        "The pattern of the brush in your hand",
        |cx| {
            let pattern = cx.pattern(0)?;
            atomic_sdk::edit::check_pattern(&pattern)?;
            brush(cx, |b| b.pattern = pattern)
        },
    ),
    cmd(
        &["size"],
        "worldedit.brush.options.size",
        "<radius>",
        "",
        &[Num],
        "The size of the brush in your hand",
        |cx| {
            let size = cx.check_radius(number(cx.args.need(0, "radius")?)?, cx.we.config.max_brush_radius)?;
            brush(cx, |b| b.size = size)
        },
    ),
    cmd(
        &["range"],
        "worldedit.brush.options.range",
        "<blocks>",
        "",
        &[Num],
        "How far the brush in your hand reaches",
        |cx| {
            let range = number::<f64>(cx.args.need(0, "range")?)?.clamp(1.0, cx.we.config.range);
            brush(cx, |b| b.range = Some(range))
        },
    ),
    // Settings
    cmd(&["/gmask", "gmask"], "worldedit.global-mask", "[mask]", "", &[Mask], "A mask for all your edits", |cx| {
        let mask = own_mask(cx)?;
        cx.tell(if mask.is_some() { "All your edits keep to this mask" } else { "Your edits have no mask now" });
        cx.with(|u| u.mask = mask);
        Ok(())
    }),
    cmd(&["/limit"], "worldedit.limit", "[blocks]", "", &[Num], "How many blocks an edit of yours may change", |cx| {
        let limit = cx.args.get(0).filter(|l| *l != "-1").map(number).transpose()?;
        cx.with(|u| u.limit = limit);
        cx.tell(limit.map_or("You have no limit of your own".into(), |l| {
            format!("Your edits change up to {}", plural(l, "block"))
        }));
        Ok(())
    }),
    cmd(&["/fast"], "worldedit.fast", "", "", &[], "Edit without history, which saves memory", |cx| {
        let on = cx.with(|u| {
            u.no_history = !u.no_history;
            u.no_history
        });
        cx.tell(if on { "Your edits cannot be undone now" } else { "Your edits can be undone again" });
        Ok(())
    }),
    cmd(
        &["toggleplace", "/toggleplace"],
        "worldedit.toggleplace",
        "",
        "",
        &[],
        "Commands go around the first position rather than you",
        |cx| {
            let first = cx.with(|u| {
                u.at_first = !u.at_first;
                u.at_first
            });
            cx.tell(if first { "Edits begin at the first position now" } else { "Edits begin where you stand now" });
            Ok(())
        },
    ),
    cmd(&["chunkinfo"], "worldedit.chunkinfo", "", "", &[], "The chunk you are in", |cx| {
        let p = cx.info()?.position.block();
        let (x, z) = (p.x >> 4, p.z >> 4);
        cx.tell(format!("Chunk {x} {z}, in r.{}.{}.mca", x >> 5, z >> 5));
        Ok(())
    }),
    cmd(&["listchunks"], "worldedit.listchunks", "", "", &[], "The chunks of the selection", |cx| {
        let (a, b) = cx.selection()?.corners();
        let n = i64::from((b.x >> 4) - (a.x >> 4) + 1) * i64::from((b.z >> 4) - (a.z >> 4) + 1);
        cx.tell(format!("{} from {} {} to {} {}", plural(n as u64, "chunk"), a.x >> 4, a.z >> 4, b.x >> 4, b.z >> 4));
        Ok(())
    }),
    cmd(&["worldedit", "we"], "worldedit.help", "[search]", "", &[Any], "All commands", help),
];

/// Edits that are not about the mask of the player.
fn plain(cx: &Cx, region: Option<Region>, action: Action, then: impl FnOnce(&Cx, Edited) + 'static) -> Result<()> {
    let mut cx = cx.clone();
    if !matches!(action, Action::Cut { .. }) {
        cx.args = Args::default();
        return bare(&cx, region, action, then);
    }
    cx.args = Args::default();
    cx.edit_then(region, action, None, then)
}

/// Without any mask: nothing in the world changes.
fn bare(cx: &Cx, region: Option<Region>, action: Action, then: impl FnOnce(&Cx, Edited) + 'static) -> Result<()> {
    let mut task = cx.session().edit(cx.space()?, action);
    task.0.region = region;
    let (cx, task) = (cx.clone(), task.start());
    spawn(async move {
        match task.await {
            Ok(done) => then(&cx, done),
            Err(e) => cx.error(e.message),
        }
    });
    Ok(())
}

fn times(d: [i32; 3], n: i32) -> [i32; 3] {
    d.map(|v| v.saturating_mul(n))
}

fn read_pos(text: &str) -> Result<BlockPos> {
    let all: Vec<i32> = text.split(',').map(number).collect::<Result<_>>()?;
    match all[..] {
        [x, y, z] => Ok(BlockPos::new(x, y, z)),
        _ => fail(format!("{text} is no position such as 10,64,-3")),
    }
}

fn wand(cx: &Cx) -> Result<()> {
    let nav = cx.args.has('n');
    let (item, about) = if nav {
        (&cx.we.config.navigation_wand, "Left click jumps there, right click goes through walls")
    } else {
        (&cx.we.config.wand, "Left click sets the first position, right click the second one")
    };
    if nav {
        let id = if item.contains(':') { item.clone() } else { format!("minecraft:{item}") };
        cx.with(|u| {
            u.tools.remove(&id);
            u.no_navigation = false;
        });
    }
    cx.player.give(Item::new(item.clone()))?;
    cx.tell(about);
    Ok(())
}

fn position(cx: &Cx, first: bool) -> Result<()> {
    let at = cx.args.get(0).map_or_else(|| Ok(cx.info()?.position.block()), read_pos)?;
    tools::select(cx, cx.space()?, at, first)
}

fn sight(cx: &Cx) -> Result<BlockPos> {
    match cx.player.looks_at(cx.we.config.range)? {
        Some(t) => Ok(t.pos),
        None => fail("There is no block in sight"),
    }
}

fn look_position(cx: &Cx, first: bool) -> Result<()> {
    tools::select(cx, cx.space()?, sight(cx)?, first)
}

fn chunk(cx: &Cx) -> Result<()> {
    let at = cx.info()?.position;
    let (low, high) = height(at.dimension);
    let (a, b) = if cx.args.has('s') {
        cx.selection()?.corners()
    } else if let Some(text) = cx.args.get(0) {
        let c: Vec<i32> = text.split(',').map(number).collect::<Result<_>>()?;
        let [x, z] = c[..] else { return fail("A chunk is such as 3,-7") };
        let p = BlockPos::new(x.saturating_mul(16), 0, z.saturating_mul(16));
        (p, p)
    } else {
        (at.block(), at.block())
    };
    let from = BlockPos::new(a.x & !15, low, a.z & !15);
    let to = BlockPos::new(b.x | 15, high, b.z | 15);
    cx.with(|u| u.selection = Selection::cuboid(at.space(), from, to));
    cx.tell(format!("Selected {}", plural((((to.x - from.x + 1) >> 4) * ((to.z - from.z + 1) >> 4)) as u64, "chunk")));
    Ok(())
}

fn sel(cx: &Cx) -> Result<()> {
    let space = cx.space()?;
    let Some(name) = cx.args.get(0) else {
        cx.with(|u| u.selection = Selection::new(u.selection.kind, space));
        cx.tell("Nothing is selected now");
        return Ok(());
    };
    let Some((name, kind)) = KINDS.iter().find(|k| k.0 == name) else {
        return fail(format!("There are {}", SHAPES.join(", ")));
    };
    cx.with(|u| {
        // A box can go on as another box.
        let boxes = |k: Kind| matches!(k, Kind::Cuboid | Kind::Extend);
        if boxes(u.selection.kind) && boxes(*kind) {
            u.selection.kind = *kind;
        } else {
            u.selection = Selection::new(*kind, space);
        }
    });
    cx.tell(format!(
        "{name}: {}",
        match kind {
            Kind::Cuboid => "left click one corner, right click the other",
            Kind::Extend => "left click begins, right click adds",
            Kind::Polygon => "left click begins, right click adds corners",
            Kind::Ellipsoid | Kind::Sphere | Kind::Cylinder => "left click the middle, right click how far",
            Kind::Convex => "left click begins, right click adds points",
            Kind::Fuzzy => "click something to select all that is connected",
        }
    ));
    Ok(())
}

fn directions(cx: &Cx, i: usize) -> Result<Vec<[i32; 3]>> {
    let at = cx.info()?.position;
    let text = cx.args.get(i).unwrap_or("me");
    let one = |t: &str| words::direction(t, at.yaw, at.pitch, false);
    one(text).map(|d| vec![d]).or_else(|_| text.split(',').map(one).collect())
}

fn stretch(cx: &Cx, sign: i32) -> Result<()> {
    let n: i32 = number(cx.args.need(0, "number of blocks")?)?;
    let back = cx.args.get(1).and_then(|b| b.parse::<i32>().ok());
    let steps = directions(cx, 1 + usize::from(back.is_some()))?;
    cx.select(|s| {
        for d in steps {
            for (d, n) in [(d, n), (d.map(|v| -v), back.unwrap_or(0))] {
                // Contracting pulls the side behind along, as people know it.
                let d = times(d, n);
                if sign > 0 {
                    s.grow(d.map(|v| v.min(0)), d.map(|v| v.max(0)))?;
                } else {
                    s.grow(d.map(|v| v.max(0)), d.map(|v| v.min(0)))?;
                }
            }
        }
        Ok(())
    })
}

fn inset(cx: &Cx, sign: i32) -> Result<()> {
    let n = number::<i32>(cx.args.need(0, "number of blocks")?)? * sign;
    let (flat, tall) = (!cx.args.has('v'), !cx.args.has('h'));
    let d = [if flat { n } else { 0 }, if tall { n } else { 0 }, if flat { n } else { 0 }];
    cx.select(|s| s.grow(d.map(|v| -v), d))
}

fn size(cx: &Cx) -> Result<()> {
    if cx.args.has('c') {
        let Some(size) = cx.session().state()?.clipboard else { return fail("There is nothing in the clipboard") };
        cx.tell(format!("The clipboard is {} x {} x {}", size[0], size[1], size[2]));
        return Ok(());
    }
    let s = cx.selection()?;
    let (a, b) = s.corners();
    let d = [b.x - a.x + 1, b.y - a.y + 1, b.z - a.z + 1];
    cx.tell(format!("From {} {} {} to {} {} {}: {} x {} x {}", a.x, a.y, a.z, b.x, b.y, b.z, d[0], d[1], d[2]));
    bare(cx, Some(s.region()?), Action::Count { mask: "#true".into() }, |cx, done| {
        cx.tell(plural(done.changed, "block"))
    })
}

fn line(cx: &Cx, curve: bool) -> Result<()> {
    let s = cx.selection()?;
    if curve && s.kind != Kind::Convex {
        return fail("Take //sel convex and click the points of the curve");
    }
    let radius = cx.check_radius(cx.args.number(1, 0.0)?, cx.we.config.max_brush_radius)?;
    cx.edit(None, Action::Line { points: s.points, pattern: cx.pattern(0)?, radius, hollow: cx.args.has('h'), curve })
}

/// Take the selection along, once the edit is done.
fn moved(cx: &Cx, region: Region, action: Action, by: [i32; 3]) -> Result<()> {
    let along = cx.args.has('s');
    // The mask says what is taken here, not where it may go.
    let mut cx = cx.clone();
    cx.args = Args::default();
    cx.edit_then(Some(region), action, None, move |cx, done| {
        cx.tell(format!("{} changed in {}", plural(done.changed, "block"), time(&done)));
        if along {
            let _ = cx.with(|u| u.selection.shift(by));
        }
    })
}

fn shove(cx: &Cx) -> Result<()> {
    let mut args = cx.clone();
    let n: i32 = args.args.leading(1);
    let by = times(tools::towards(&args, 0)?, n);
    let leave = args.args.get(1).map(|_| args.pattern(1)).transpose()?;
    let a = &cx.args;
    let action =
        Action::Move { by, leave, skip_air: a.has('a'), entities: a.has('e'), biomes: a.has('b'), only: a.value('m') };
    moved(cx, cx.region()?, action, by)
}

fn stack(cx: &Cx) -> Result<()> {
    let mut args = cx.clone();
    let n: u32 = args.args.leading(1);
    let step = tools::towards(&args, 0)?;
    let s = cx.selection()?;
    let (from, to) = s.corners();
    let size = [to.x - from.x + 1, to.y - from.y + 1, to.z - from.z + 1];
    let a = &cx.args;
    let by = if a.has('r') { step } else { std::array::from_fn(|i| step[i] * size[i]) };
    let action = Action::Stack {
        by,
        times: n,
        skip_air: a.has('a'),
        entities: a.has('e'),
        biomes: a.has('b'),
        only: a.value('m'),
    };
    moved(cx, s.region()?, action, times(by, n as i32))
}

fn formula(cx: &Cx, i: usize) -> Result<String> {
    let text = cx.args.rest(i);
    if text.is_empty() { fail("There is the formula missing") } else { Ok(text) }
}

fn coordinates(cx: &Cx) -> Result<Coordinates> {
    Ok(if cx.args.has('r') {
        Coordinates::World
    } else if cx.args.has('o') {
        Coordinates::From(cx.here()?)
    } else if cx.args.has('c') {
        Coordinates::Center
    } else {
        Coordinates::Unit
    })
}

fn radius_of<const N: usize>(cx: &Cx, i: usize) -> Result<[f64; N]> {
    let r = radii::<N>(cx.args.need(i, "radius")?)?;
    r.iter().try_for_each(|r| cx.check_radius(*r, cx.we.config.max_radius).map(drop))?;
    Ok(r)
}

fn sphere(cx: &Cx, hollow: bool) -> Result<()> {
    let radius = radius_of::<3>(cx, 1)?;
    let up = if cx.args.has('r') { radius[1] as i32 } else { 0 };
    let ball = Region::Ellipsoid { center: add(cx.here()?, [0, up, 0]), radius };
    cx.edit(if hollow { ball.shell() } else { ball }, Action::set(cx.pattern(0)?))
}

fn cylinder(cx: &Cx, hollow: bool) -> Result<()> {
    let (radius, center) = (radius_of::<2>(cx, 1)?, cx.here()?);
    // A negative height goes down.
    let h = cx.args.number::<i32>(2, 1)?.clamp(-384, 384);
    let (min_y, max_y) = if h < 0 { (center.y + h, center.y - 1) } else { (center.y, center.y + h.max(1) - 1) };
    let pattern = cx.pattern(0)?;
    cx.edit(
        Region::Cylinder { center, radius, min_y, max_y },
        if hollow { Action::Walls { pattern } } else { Action::set(pattern) },
    )
}

fn pyramid(cx: &Cx, hollow: bool) -> Result<()> {
    let size = cx.check_radius(number(cx.args.need(1, "size")?)?, cx.we.config.max_radius)? as i32;
    let shape = Region::Pyramid { base: cx.here()?, size };
    cx.edit(if hollow { shape.shell() } else { shape }, Action::set(cx.pattern(0)?))
}

/// A cylinder around the player.
fn around(cx: &Cx, i: usize, default: f64, up: i32) -> Result<Region> {
    let (at, r) = (cx.here()?, cx.radius(i, default)?);
    let (low, high) = height(cx.info()?.position.dimension);
    let clamp = |y: i32| y.clamp(low, high);
    let up = up.max(0);
    Ok(Region::Cylinder {
        center: at,
        radius: [r; 2],
        min_y: clamp(at.y.saturating_sub(up)),
        max_y: clamp(at.y.saturating_add(up)),
    })
}

/// A box around the player.
fn near(cx: &Cx, r: f64) -> Result<Region> {
    let (at, r) = (cx.here()?, r as i32);
    let (low, high) = height(cx.info()?.position.dimension);
    let y = |y: i32| y.clamp(low, high);
    Ok(Region::cuboid(BlockPos::new(at.x - r, y(at.y - r), at.z - r), BlockPos::new(at.x + r, y(at.y + r), at.z + r)))
}

fn square(cx: &Cx, from: i32, to: i32) -> Result<()> {
    let (at, r) = (cx.here()?, cx.radius(0, 1.0)? as i32 - 1);
    if from > to {
        return fail("There is nothing");
    }
    let r = r.max(0);
    cx.edit(
        Region::cuboid(BlockPos::new(at.x - r, from, at.z - r), BlockPos::new(at.x + r, to, at.z + r)),
        Action::set("air"),
    )
}

fn fill(cx: &Cx, everywhere: bool) -> Result<()> {
    cx.args.need(1, "radius")?;
    let depth = cx.args.number(2, if everywhere { 384 } else { 1 })?;
    let at = add(cx.here()?, [0, -1, 0]);
    let at = if everywhere || cx.space()?.block(at)?.is_air() { at } else { cx.here()? };
    cx.edit(None, Action::Fill { at, pattern: cx.pattern(0)?, radius: cx.radius(1, 5.0)?, depth, everywhere })
}

fn still(cx: &Cx, fluid: &str) -> Result<()> {
    cx.args.need(0, "radius")?;
    cx.edit(None, Action::FixFluid { at: cx.here()?, fluid: fluid.into(), radius: cx.radius(0, 5.0)? })
}

fn paste(cx: &Cx) -> Result<()> {
    let a = &cx.args;
    let (keep, only) = (a.has('s') || a.has('n'), a.value('m'));
    let at = if a.has('o') { None } else { Some(cx.here()?) };
    let (skip_air, entities, biomes, select) = (a.has('a'), a.has('e'), a.has('b'), a.has('n'));
    let action = Action::Paste { at, skip_air, entities, biomes, only, select, also: Vec::new() };
    let space = cx.space()?;
    let mut cx = cx.clone();
    cx.args = Args::default();
    cx.edit_then(None, action, None, move |cx, done| {
        if let (true, Some(a), Some(b)) = (keep, done.from, done.to) {
            cx.with(|u| u.selection = Selection::cuboid(space, a, b));
        }
        cx.tell(if select {
            "That is where it would go".into()
        } else {
            format!("{} pasted in {}", plural(done.changed, "block"), time(&done))
        });
    })
}

fn schematic(cx: &Cx) -> Result<()> {
    let what = cx.args.need(0, "word save, load, list or delete")?;
    let allowed = |of: &str| if cx.player.has(of) { Ok(()) } else { fail(format!("You need the permission {of}")) };
    let name = || cx.args.need(1, "name").map(|_| cx.args.rest(1));
    match what {
        "list" | "ls" | "all" => {
            let (page, find) = match cx.args.get(1).map(|p| p.parse::<usize>()) {
                Some(Ok(page)) => (page.max(1), String::new()),
                _ => (1, cx.args.rest(1)),
            };
            plain(cx, None, Action::Files, move |cx, done| {
                let all: Vec<&String> = done.names.iter().filter(|n| n.contains(&find)).collect();
                cx.tell(format!(
                    "{}, page {page} of {}",
                    plural(all.len() as u64, "schematic"),
                    all.len().div_ceil(20).max(1)
                ));
                for name in all.iter().skip((page - 1) * 20).take(20) {
                    let line = Text::new(name.as_str())
                        .aqua()
                        .on_click_run(format!("//schem load {name}"))
                        .on_hover("Load it");
                    cx.player.tell(line);
                }
            })
        }
        "load" => {
            allowed("worldedit.clipboard.schematic.load")?;
            let file = name()?;
            plain(cx, None, Action::Load { file: file.clone() }, move |cx, _| {
                cx.tell(format!("{file} is in the clipboard. //paste puts it down"))
            })
        }
        "save" => {
            allowed("worldedit.clipboard.schematic.save")?;
            let file = name()?;
            plain(cx, None, Action::Save { file: file.clone(), overwrite: cx.args.has('f') }, move |cx, _| {
                cx.tell(format!("{file} is saved"))
            })
        }
        "delete" | "del" | "d" => {
            allowed("worldedit.clipboard.schematic.delete")?;
            let file = name()?;
            plain(cx, None, Action::DeleteFile { file: file.clone() }, move |cx, _| cx.tell(format!("{file} is gone")))
        }
        _ => fail("There is save, load, list and delete"),
    }
}

fn history(cx: &Cx, undo: bool) -> Result<()> {
    let n: u32 = cx.args.number(0, 1)?;
    let session = match cx.args.get(1) {
        None => cx.session(),
        Some(_) if !cx.player.has("worldedit.history.others") => {
            return fail("You need the permission worldedit.history.others");
        }
        Some(name) => match server::find_player(name) {
            Some(p) => Session::of(&p),
            None => return fail(format!("{name} is not here")),
        },
    };
    let task = if undo { session.undo(n) } else { session.redo(n) };
    let cx = cx.clone();
    spawn(async move {
        match task.await {
            Ok(done) if done.edits == 0 => {
                cx.error(if undo { "There is nothing left to undo" } else { "There is nothing left to redo" })
            }
            Ok(done) => {
                let what = if undo { "undone" } else { "redone" };
                cx.tell(format!(
                    "{} {what}: {} in {}",
                    plural(done.edits.into(), "edit"),
                    plural(done.changed, "block"),
                    time(&done)
                ));
            }
            Err(e) => cx.error(e.message),
        }
    });
    Ok(())
}

fn butcher(cx: &Cx) -> Result<()> {
    let has = |c| cx.args.has('f') || cx.args.has(c);
    const FRIENDS: [(char, &[&str]); 5] = [
        ('n', &["villager", "wandering_trader"]),
        ('g', &["iron_golem", "snow_golem", "copper_golem"]),
        ('b', &["bat"]),
        ('w', &["cod", "salmon", "tropical_fish", "pufferfish", "squid", "glow_squid", "tadpole"]),
        ('r', &["armor_stand"]),
    ];
    let mut kinds: Vec<String> = tools::MONSTERS.iter().map(|m| m.to_string()).collect();
    for (flag, names) in FRIENDS {
        if has(flag) {
            kinds.extend(names.iter().map(|n| n.to_string()));
        }
    }
    if has('a') {
        let special = |n: &String| kinds.contains(n) || FRIENDS.iter().any(|f| f.1.contains(&n.as_str()));
        let animals: Vec<String> = tools::mobs().into_iter().filter(|n| !special(n)).collect();
        kinds.extend(animals);
    }
    gone(cx, 0, Action::RemoveEntities { kinds, named: has('t'), tamed: has('p') })
}

fn remove(cx: &Cx) -> Result<()> {
    let what = cx.args.need(0, "kind")?;
    cx.args.need(1, "radius")?;
    let all = server::names(Registry::Entity);
    let ending =
        |ends: &[&str]| all.iter().filter(|n| ends.iter().any(|e| n.ends_with(e))).cloned().collect::<Vec<String>>();
    let kinds: Vec<String> = match what.trim_end_matches('s') {
        "all" => tools_and_things(&all),
        "item" | "drop" => vec!["item".into()],
        "arrow" | "projectile" => ending(&["arrow", "trident"]),
        "boat" => ending(&["_boat", "_raft"]),
        "minecart" | "cart" => ending(&["minecart"]),
        "tnt" => vec!["tnt".into()],
        "xp" | "orb" => vec!["experience_orb".into()],
        "painting" => vec!["painting".into()],
        "itemframe" | "frame" => ending(&["item_frame"]),
        "armorstand" | "stand" => vec!["armor_stand".into()],
        "endercrystal" | "crystal" => vec!["end_crystal".into()],
        "fallingblock" => vec!["falling_block".into()],
        _ => {
            let name = what.trim_start_matches("minecraft:");
            if name == "player" || !all.iter().any(|n| n == name) {
                return fail(format!("There is no {what}"));
            }
            vec![name.into()]
        }
    };
    gone(cx, 1, Action::RemoveEntities { kinds, named: true, tamed: true })
}

/// What is no mob and no player.
fn tools_and_things(all: &[String]) -> Vec<String> {
    let mobs = tools::mobs();
    all.iter().filter(|n| *n != "player" && !mobs.contains(n)).cloned().collect()
}

fn gone(cx: &Cx, i: usize, action: Action) -> Result<()> {
    let at = cx.here()?;
    let r = match cx.args.get(i) {
        Some("-1") => 1000.0,
        _ => cx.radius(i, 50.0)?,
    };
    cx.edit_then(Some(Region::sphere(at, r)), action, None, |cx, done| {
        let n = done.changed;
        cx.tell(format!("{n} {} gone", if n == 1 { "entity is" } else { "entities are" }));
    })
}

fn own_mask(cx: &Cx) -> Result<Option<String>> {
    let mask = cx.args.rest(0);
    if mask.is_empty() || mask == "none" {
        return Ok(None);
    }
    check_mask(&mask)?;
    Ok(Some(mask))
}

fn brush(cx: &Cx, change: impl FnOnce(&mut Brush)) -> Result<()> {
    let item = tools::held(cx)?;
    let done = cx.with(|u| match u.tools.get_mut(&item) {
        Some(Tool::Brush(b)) => {
            change(b);
            true
        }
        _ => false,
    });
    if !done {
        return fail("There is no brush in your hand");
    }
    cx.tell("The brush is changed");
    Ok(())
}

fn help(cx: &Cx) -> Result<()> {
    let find = cx.args.rest(0);
    if find == "version" {
        cx.tell(format!("worldedit {}", env!("CARGO_PKG_VERSION")));
        return Ok(());
    }
    let mine = |c: &&Cmd| {
        cx.player.has(c.permission)
            && (c.names.iter().any(|n| n.contains(&find)) || c.about.to_lowercase().contains(&find))
    };
    let mut n = 0;
    for c in COMMANDS.iter().filter(mine) {
        let name = format!("/{}", c.names[0]);
        let line = Text::new(&name)
            .aqua()
            .append(Text::new(format!(" {} ", c.usage)).gold())
            .append(Text::new(c.about).gray());
        cx.player.tell(line.on_click_suggest(format!("{name} ")));
        n += 1;
    }
    if n == 0 { fail("There is no such command") } else { Ok(()) }
}

/// Run a vanilla command as the player, there.
pub fn run_as(cx: &Cx, line: &str, at: Option<BlockPos>) -> Result<()> {
    let place = at.map_or(String::new(), |p| format!("positioned {} {} {} ", p.x, p.y, p.z));
    let done = server::run_command(&format!("execute as {0} at {0} {place}run {line}", cx.player.name))?;
    if done.success { Ok(()) } else { fail("The command did nothing") }
}

const BRUSH: &str = "worldedit.brush";
const SAVED: &[&str] = &["save", "load", "list", "none"];

fn brush_command(cx: &Cx) -> Result<()> {
    let key = |name: &str| format!("brush/{}/{name}", cx.player.id);
    let Some(name) = cx.args.get(0) else {
        for (name, usage, _, _, about) in BRUSHES {
            let line = Text::new(format!("/brush {name}"))
                .aqua()
                .append(Text::new(format!(" {usage} ")).gold())
                .append(Text::new(*about).gray());
            cx.player.tell(line.on_click_suggest(format!("/brush {name} ")));
        }
        return Ok(());
    };
    let bind = |b: Brush| {
        let item = tools::held(cx)?;
        if item.trim_start_matches("minecraft:") == cx.we.config.wand.trim_start_matches("minecraft:") {
            return fail("This item is the wand already");
        }
        cx.with(|u| {
            u.points.clear();
            u.tools.insert(item, Tool::Brush(Box::new(b)))
        });
        Ok(())
    };
    match name {
        "none" => {
            let item = tools::held(cx)?;
            tools::unbind(cx, &item);
            cx.tell("The item is an ordinary one again");
        }
        "save" => {
            let name = cx.args.need(1, "name")?;
            let item = tools::held(cx)?;
            let Some(Tool::Brush(b)) = cx.with(|u| u.tools.get(&item).cloned()) else {
                return fail("There is no brush in your hand");
            };
            storage::set(&key(name), &*b)?;
            cx.tell(format!("The brush {name} is saved"));
        }
        "load" => {
            let name = cx.args.need(1, "name")?;
            let Some(b) = storage::get::<Brush>(&key(name))? else { return fail(format!("You have no brush {name}")) };
            may(cx, &b)?;
            bind(b)?;
            cx.tell(format!("The brush {name} is in your hand"));
        }
        "list" => {
            let all: Vec<String> =
                storage::keys(&key(""))?.iter().filter_map(|k| k.rsplit('/').next()).map(String::from).collect();
            cx.tell(if all.is_empty() { "You have saved no brush".into() } else { all.join(", ") });
        }
        _ => {
            let Some(kind) = tools::brush_kind(name) else {
                return fail(format!("There is no brush {name}. /brush lists them"));
            };
            let mut cx = cx.clone();
            cx.args.words.remove(0);
            let b = tools::new_brush(&cx, kind.0)?;
            may(&cx, &b)?;
            bind(b)?;
            cx.tell(format!("{}: {}", kind.0, kind.4));
        }
    }
    Ok(())
}

/// Commands of a brush run with the rights of the server.
fn may(cx: &Cx, b: &Brush) -> Result<()> {
    let special = matches!(b.make, tools::Make::Command { .. });
    if special && !cx.player.has("worldedit.brush.command") {
        fail("You need the permission worldedit.brush.command")
    } else {
        Ok(())
    }
}

fn register(
    app: &mut App,
    we: &Rc<We>,
    names: &'static [&'static str],
    permission: &str,
    about: &str,
    usage: &str,
    suggest: impl Fn(&[&str], &str) -> Vec<String> + 'static,
    flags: impl Fn(&str) -> String + 'static,
    run: fn(&Cx) -> Result<()>,
) {
    let mut c = app.command(names[0]).about(about).permission(permission);
    for n in &names[1..] {
        c = c.alias(n);
    }
    let we = we.clone();
    let cx = move |player: &Player, line: &str| {
        Ok::<Cx, atomic_sdk::Error>(Cx {
            we: we.clone(),
            player: player.clone(),
            args: Args::read(line, &flags(line))?,
        })
    };
    if usage.is_empty() {
        return c.run(move |c, ()| run(&cx(&c.player, "")?));
    }
    c.arg(arg::line(usage, move |_, before, typed| Ok(suggest(before, typed))).optional())
        .run(move |c, (line,)| run(&cx(&c.player, line.as_deref().unwrap_or(""))?));
}

pub fn add_all(app: &mut App, we: &Rc<We>) {
    let mut known: Vec<&str> = Vec::new();
    let mut permit = |app: &mut App, name: &'static str, about: &str| {
        if !known.contains(&name) {
            known.push(name);
            app.permission(name, about, Access::Granted);
        }
    };
    for c in COMMANDS {
        permit(app, c.permission, c.about);
        register(
            app,
            we,
            c.names,
            c.permission,
            c.about,
            c.usage,
            |before, typed| words::suggest(c.words, c.flags, before, typed),
            |_| c.flags.into(),
            c.run,
        );
    }
    permit(app, walk::JUMP, "Jump where you look with the item that travels");
    permit(app, walk::THROUGH, "Go through walls with the item that travels");
    permit(app, BRUSH, "Bind brushes to items and use them");
    permit(app, "worldedit.brush.command", "Brushes that run commands with the rights of the server");
    permit(app, "worldedit.clipboard.schematic.load", "Load schematics");
    permit(app, "worldedit.clipboard.schematic.save", "Save schematics");
    permit(app, "worldedit.clipboard.schematic.delete", "Delete schematics");
    permit(app, "worldedit.history.others", "Undo and redo what others did");
    permit(app, UNLIMITED, "Edit without limits");
    let flags_of = |line: &str| line.split_whitespace().next().and_then(tools::brush_kind).map_or("", |b| b.2);
    let suggest = move |before: &[&str], typed: &str| match before.first() {
        None => {
            let all = BRUSHES.iter().map(|b| b.0).chain(SAVED.iter().copied());
            all.filter(|n| n.starts_with(typed)).map(String::from).collect()
        }
        Some(name) => tools::brush_kind(name).map_or_else(Vec::new, |b| words::suggest(b.3, b.2, &before[1..], typed)),
    };
    register(
        app,
        we,
        &["brush", "br", "/brush", "/br"],
        BRUSH,
        "Bind a brush to the item in your hand",
        "[kind] [arguments]",
        suggest,
        move |l| flags_of(l).into(),
        brush_command,
    );
}

/// An edit of another plugin in the name of a player.
pub fn on_behalf(we: &Rc<We>, edit: worldedit_api::Do) -> Result<()> {
    let Some(player) = server::players().into_iter().find(|p| p.id == edit.player) else {
        return fail("The player is not here");
    };
    let cx = Cx { we: we.clone(), player, args: Args::default() };
    cx.edit_then(edit.region, edit.action, edit.mask, |cx, done| {
        cx.tell(format!("{} changed in {}", plural(done.changed, "block"), time(&done)));
    })
}
