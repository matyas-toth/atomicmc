# Resource packs

A resource pack gives the server its own look: models for items, pictures in text, sounds, other textures for blocks. Put it into the folder `packs/` next to `network.toml` or `server.toml`, and every player gets it when they join. There is no website to upload it to, and no checksum to copy.

```text
my-server/
├── network.toml
└── packs/
    ├── fish/
    │   └── assets/fish/...
    └── shop/
        └── assets/shop/...
```

Each folder in `packs/` is a pack as you would put it into `resourcepacks` of the game, with its `assets`. A `pack.mcmeta` is not needed. The server makes one file out of all of them:

- Folders count in the order of their names. If two have the same file, the last one wins.
- Lists that belong together are joined instead: fonts, atlases, languages and `sounds.json`. So two plugins can both add pictures to `minecraft:default`.
- The same files always make the same pack, so players who have it do not download it again.

The pack comes over the same address and port as the game. Nothing has to be opened in the firewall for it.

## Settings

All of them are optional, in `network.toml` or `server.toml`:

```toml
[resource_pack]
required = true
prompt = "We have fish. You want to see them."
```

| Setting | Default | |
| --- | --- | --- |
| `required` | `true` | Who declines the pack cannot play. With `false` they can, and plugins see it in `resource_pack` of `PlayerInfo` |
| `prompt` | | What the client says when it asks the player |
| `url` | | Where the finished file is, if players are to get it from somewhere else, such as a CDN for thousands of them. It has to be the same file as that of the server, which is at `http://<address>/pack.zip` |
| `address` | The one the player typed | How players reach this server for the download, as `host:port`. Needed behind a proxy such as [Velocity](velocity.md) |

## Changing it while the server runs

[`network reload`](reload.md) reads the folders again. Those who play get the new pack at once; the client shows its loading screen for a moment.

## Pictures in text, and items with models

- An item has a model of a pack with the component `item_model`: `/give @s paper[item_model="fish:carp"]` looks for `assets/fish/items/carp.json`.
- A picture in text is a letter of a font. Chat, titles, boss bars, prefixes of ranks, holograms and the titles of menus can have them.
- Plugins do both: see [fonts](sdk/reference.md#8-text), [items](sdk/reference.md#9-items), and [rigs](sdk/figures.md#rigs) for models that move.

## What to know

- Clients take up to 250 MiB. Small packs are kinder: 1 MiB is there in a second.
- The download is plain HTTP, like the game itself without online mode. Do not put secrets into a pack.
- A server behind a proxy that hides its port from players needs `address`, or a `url`.
