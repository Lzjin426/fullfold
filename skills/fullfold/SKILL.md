---
name: fullfold
description: Read, search and organize the user's Fullfold library — local web clippings, saved articles, highlight annotations, images — with the `fullfold-cli` command line tool. Use it whenever a task touches the user's clippings, reading list, saved articles, screenshots or image library (剪藏, 网页剪藏, 收藏的文章, 高亮, 批注, 素材库, 图库) — to find or summarize something, quote a highlight, check what is in the inbox, or tag, file and archive items.
---

# Fullfold: the user's clippings and visual library

Fullfold is a local-first web clipper and image library. Everything lives in a
library folder; `fullfold-cli` reads and writes it directly, so it works while
the app is closed or open. The library's files are the source of truth: never
edit `item.json` or `.fullfold/` yourself — go through the CLI.

Start with:

```sh
fullfold-cli --version     # is the command there?
fullfold-cli status        # which library, how many items
```

If the command is missing, the app ships it:

- **macOS:** `/Applications/Fullfold.app/Contents/MacOS/fullfold-cli`
- **Windows:** `fullfold-cli.exe` sits next to `Fullfold.exe` — in the
  installer default `%LOCALAPPDATA%\Programs\Fullfold`, or in the unpacked
  portable zip folder (the installer only adds it to `PATH` if the user
  checked that option).
- **Linux:** `fullfold-cli` beside the `fullfold` binary in the release folder

Add it to `PATH` or call it by absolute path. `docs/AGENT_INSTALL.md` in the
repository has the full install and skill-link steps.

**The command line is off by default.** If a command exits with code 5 and
says 命令行工具已在设置中关闭, ask the user to open **Fullfold → Settings →
Agent** and click 一键安装并配置. Do not edit the settings file behind their
back. Even when enabled, the CLI is read-only unless the user turns on
「允许 Agent 写入资料库」; write commands then fail with `cli_write_disabled`.

## Commands

```
fullfold-cli status                              library, counts, folders, tags
fullfold-cli list [WORDS…] [filters]             newest first, 20 per page
fullfold-cli search WORDS… [filters]             words are AND; searches body,
                                                 highlights and notes too
fullfold-cli read ID [--max-chars N]             metadata, Markdown body,
                                                 every highlight and annotation
fullfold-cli import PATH… [--tag T] [--folder F] images or Markdown articles
fullfold-cli tag ID… --add T | --remove T | --set T,T | --clear
fullfold-cli folder list|create|rename|delete|add|remove …
fullfold-cli archive ID… / unarchive ID…
fullfold-cli file ID… [--folder F]               mark filed, optionally file it
fullfold-cli note ID TEXT… / --clear
fullfold-cli export-quiet ID --out DIR [--format md|xml]
fullfold-cli guide                               the whole guide
```

Filters: `--space clips|gallery|all`, `--status inbox|filed|archived|trashed`,
`--folder ID|NAME`, `--folder-id ID`, `--tag NAME`, `--color '#RRGGBB'`, `--favorite`,
`--unread`, `--sort`, `--limit` (max 500), `--offset`.
Global: `--library PATH`, `--json`.

Every command takes `--json` (single-line JSON, `"ok": true`). Errors go to
stderr, also as JSON, with a stable exit code: 0 ok, 2 usage, 3 library,
4 not found, 5 disabled or write not allowed (`cli_write_disabled`), 6 unsupported.
There is no delete-item, purge or empty-trash CLI command on purpose.

## Working in someone's library

- Read first: `status`, then `search` / `list`, then `read` the one item you
  need. Do not load a whole library with `--limit 500` unless asked.
- Quote highlights from `read`: each has `quote`, `color`, `note` and the
  highlight id. They are read-only for the CLI.
- Tags are lowercase and de-duplicated; folders accept an id or a unique name.
- `archive`, `file`, `tag` and `note` are reversible. There is **no delete
  command** on purpose: the trash and permanent deletion stay with the user in
  the app.
- The user's real library is production data. For experiments, point
  `--library` at a temporary library, never at theirs.
- After a batch edit, report the ids you changed so the user can undo
  (`unarchive`, `tag --remove`, `folder remove`).

## More

- `references/guide.md` — full reference, JSON shapes, export and troubleshooting
  (also printed by `fullfold-cli guide`).
- `scripts/check_update.py` — checks this skill against the repository, is
  symlink-aware and degrades quietly offline:
  `python scripts/check_update.py --json`.
