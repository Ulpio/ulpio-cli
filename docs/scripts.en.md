# Using Ulpio in scripts

[Português](scripts.md) | English

This guide describes what a script can rely on without breaking in a new version. From 1.0 on:

- the commands, options, JSON fields, exit codes and files described here are not renamed or removed in any 1.x version;
- fields, commands and options **may be added**: ignore the ones you do not know;
- messages meant for people (everything that is not `--json`) may change at any time and depend on the language. Do not parse them.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | It worked, including when there was nothing to do or a package was skipped (pinned, in use) |
| `1` | Something failed, was cancelled at the confirmation or was not found. With several packages, one failure is enough; the others go on normally |
| `2` | Invalid command or option |
| `130` | Interrupted with Ctrl-C |

`ulpio outdated` exits with `0` even when there are new versions: check whether the list is empty. `search` and `history <text>` exit with `1` when they find nothing.

Use `-y` with the commands that ask for confirmation. It does not choose between similar packages: give the exact ID.

## `--json` output

The JSON goes to standard output. Warnings and errors go to standard error, and after a failure standard output may be empty: check the exit code before reading it.

`?` marks a field that can be `null`.

### `ulpio list --json` and `ulpio outdated --json`

A list of objects, empty (`[]`) if there is nothing:

| Field | Type | What it is |
|---|---|---|
| `id` | string | ID in the catalog |
| `name` | string? | Name; `null` if the package left the catalog |
| `found` | boolean | It is installed in Windows |
| `installed_version` | string? | Installed version, if Windows reports it |
| `latest_version` | string? | Newest version in the catalog |
| `source` | string? | `winget` or the tap (`user/repository`) |
| `outdated` | boolean | There is a newer version |
| `managed` | boolean | It is on Ulpio's list |
| `pinned` | boolean | It is pinned: `update` leaves it alone |

### `ulpio search <term> --json`

A list with `id`, `name`, `latest_version`, `source` (strings) and `managed` (boolean). It has at most 30 results; with `--all`, every one.

### `ulpio info <package> --json`

An object with `id`, `name`, `latest_version`, `source` (strings), `found`, `managed`, `pinned` (booleans), `installed_version`, `description`, `publisher`, `homepage`, `license` and `release_notes_url` (strings?). The description is in the Windows language, if the catalog has it.

With `--versions`, a list of strings, from the newest version to the oldest.

### `ulpio history [text] --json`

A list, from the newest change to the oldest. It has 30; `-n` changes how many.

| Field | Type | What it is |
|---|---|---|
| `time` | string | Local time, `2026-12-13T14:05:09` |
| `action` | string | `install`, `update` or `remove` |
| `id` | string | ID in the catalog |
| `from` | string? | Previous version |
| `to` | string? | New version |

## Files

They are in `%LOCALAPPDATA%\ulpio`. A new version of Ulpio reads the files of the old ones and ignores fields it does not know. Prefer changing them with the commands: when saving, Ulpio drops comments and unknown fields.

**`config.toml`**, changed by `ulpio config`. Every field is optional:

| Field | Values |
|---|---|
| `update_scope` | `"ulpio"` (default) or `"all"` |
| `sync_path` | Path of the synced list |
| `downloads` | Simultaneous downloads, from 1 to 16 (default: 6) |
| `language` | `"pt"` or `"en"`; without it, the Windows language |
| `hold` | Pinned IDs that Ulpio does not manage |
| `first_run_asked` | Internal |

**`packages.toml`**, the list of managed packages. Each `[[package]]` has `id`, `source`, `alias` (optional), `pinned` and `auto_pinned` (pinned by Ulpio itself, because the program updates on its own). The installed version is not here: Windows is the one that knows it.

**Exported list** (`ulpio export`, read by `ulpio restore`):

```toml
format = 1

[[package]]
id = "Git.Git"
source = "winget"
pinned = false
auto_pinned = false
```

`format`, `id` and `source` are required. If the format ever changes in an incompatible way, `format` becomes `2`; an old Ulpio refuses the file instead of misreading it, and a new one keeps reading `1`.

The other files in the folder are internal and may change.

## Environment variables

`ULPIO_LANG` (`pt` or `en`) chooses the language of the messages and overrides the setting.
