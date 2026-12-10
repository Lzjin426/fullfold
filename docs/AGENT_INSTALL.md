# Installing Fullfold for an AI agent

These instructions are for an AI coding agent (Claude Code, Codex, Cursor or
another) that a user asked to "install the Fullfold skill and command line".
Follow the steps in order and use the section for your agent. Ask the user
before changing their shell profile.

Fullfold is a local-first web clipper and image library. Its data is a plain
library folder, and the `fullfold-cli` command reads and writes it directly.
The `fullfold` skill teaches you to use that command. Install both: the skill
does nothing without the command.

## 1. Find or install `fullfold-cli`

Check first:

```sh
fullfold-cli --version
```

If it prints `fullfold-cli <version>`, go to step 2. Otherwise the command ships
inside the Fullfold app:

- **macOS:** in `/Applications/Fullfold.app/Contents/MacOS/fullfold-cli`.
  Link it yourself (no administrator password needed):

  ```sh
  mkdir -p ~/.local/bin
  ln -sf /Applications/Fullfold.app/Contents/MacOS/fullfold-cli ~/.local/bin/fullfold-cli
  ```

  If `~/.local/bin` is not on `PATH`, ask the user before adding
  `export PATH="$HOME/.local/bin:$PATH"` to their shell profile, and call the
  command by absolute path until then.

- **Windows:** `fullfold-cli.exe` sits beside `Fullfold.exe`:
  - **Installer:** `%LOCALAPPDATA%\Programs\Fullfold\fullfold-cli.exe`. The
    installer can add that folder to the user `PATH`, but the task is
    **unchecked by default** — check it, or call the CLI by absolute path.
  - **Portable zip:** the folder the user unpacked.

  Add the folder to `PATH` only with the user's agreement.

- **Linux:** `fullfold-cli` sits beside the `fullfold` binary in the unpacked
  release folder. Link it into a folder on `PATH`:

  ```sh
  ln -sf <package>/fullfold-cli ~/.local/bin/fullfold-cli
  ```

If the app is not installed, ask the user to install Fullfold from
<https://github.com/Lzjin426/fullfold/releases> and open it once, then continue.

## 2. Turn the command line on

The command line is **off by default**. Any command except `--version`,
`--help` and `guide` exits with code 5 and the message
`命令行工具已在设置中关闭，请在 Fullfold 设置中开启`.

Ask the user to open **Fullfold → Settings** and turn on **命令行工具**
(the same switch is `cli_enabled` in the settings file; do not edit that file
for them).

## 3. Install the skill

The skill lives in this repository at `skills/fullfold/`.

### Claude Code

```sh
npx skills add Lzjin426/fullfold -g -a claude-code -y
```

This puts the skill in `~/.claude/skills/fullfold/`.

### Codex and other agents

```sh
npx skills add Lzjin426/fullfold -g -y
```

Add `-a <agent>` if the skills CLI knows your agent (`npx skills add --help`
lists them). Without Node.js, copy `skills/fullfold/` into your agent's skills
folder.

### Symlinks: update the source, never the link

If `~/.claude/skills/fullfold` (or another skills folder) is already a symlink
or Windows junction to a checkout, **do not copy over it**: copying replaces
the link with a plain directory and disconnects the user's setup. Update the
checkout instead, or use the skills CLI's update command:

```sh
npx skills update fullfold -g
```

The skill's own checker detects this case:

```sh
python ~/.claude/skills/fullfold/scripts/check_update.py
```

It prints the real source directory when the install is a link, and never
writes into the skill.

## 4. Check

```sh
fullfold-cli --version
fullfold-cli status
```

`status` shows the library path, item counts, folders and tags.

If it reports no library, ask the user to open a library in Fullfold, or pass
`--library <path>` explicitly. If it reports that the path is not a Fullfold
library, the folder is missing `.fullfold/library.json`; do not create it by
hand.

## 5. Update later

```sh
python <skill>/scripts/check_update.py --json
```

The check caches the remote version for 24 hours, can be forced with `--force`,
and exits 0 when offline so it never blocks the agent's main task.
