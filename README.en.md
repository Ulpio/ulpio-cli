# Ulpio

[Português](README.md) | English

Ulpio is a command-line package manager for Windows, written in Rust and built on top of the winget catalog. It installs, updates and removes programs with a single command and keeps a local record of what it installed.

It speaks Portuguese if your Windows is in Portuguese, and English otherwise. To choose the language yourself, run `ulpio config language en` (or `pt`; `auto` follows Windows again).

## Installation

In PowerShell, no administrator rights needed:

```powershell
irm https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1 | iex
```

The script downloads `ulpio.exe` from the latest release, checks its SHA256, installs it to `%LOCALAPPDATA%\ulpio\bin` and adds that folder to the user `Path`. Then open a new terminal and try, for example, `ulpio install git vscode`. To update Ulpio and your packages, run `ulpio update`.

If your PC is already set up, `ulpio adopt` shows the programs the catalog recognizes and, if you confirm, starts managing them: they join `ulpio update` and the list that `ulpio export` saves for another PC.

## Commands

| Command | What it does |
|---|---|
| `ulpio` / `ulpio update [packages...]` | Updates outdated packages (all of them in the configured scope, or only the ones given). Without packages, it updates Ulpio itself first and the new version does the rest; `ulpio update ulpio` updates only Ulpio |
| `ulpio install <packages...>` | Installs one or more packages (ID, moniker, name or alias). `package@version` installs a specific version and pins it; what is already on the PC just starts being managed (`--force` installs it again) |
| `ulpio remove <packages...>` | Uninstalls silently and takes the package off the list |
| `ulpio adopt [packages...]` | Starts managing programs already on the PC, without installing anything (all the ones the catalog knows, or only the ones given). Programs that update themselves are added as pinned |
| `ulpio forget <packages...>` | Takes a package off the list without uninstalling it |
| `ulpio search <term>` | Searches the catalog and marks the managed packages. Of an app's translations, it shows the one for your Windows language; `--all` shows them all |
| `ulpio info <package>` | Details: installed and available versions, pin, description, publisher, website and license; `--versions` lists the versions in the catalog |
| `ulpio list` | Lists the managed packages with the version that is really installed |
| `ulpio tap [add\|remove\|check]` | Third-party repositories with their own recipes ([guide, in Portuguese](docs/taps.md)) |
| `ulpio outdated` | Shows what has a new version, without updating anything |
| `ulpio history [text] [-n N]` | Shows what Ulpio installed, updated and removed, with dates and versions |
| `ulpio doctor` | Checks the Ulpio installation (folders, PATH, catalog, list, commands) and tells how to fix each problem |
| `ulpio completions <shell>` | Generates the script that completes commands with Tab (`powershell`, `bash`, `zsh`, `fish`, `elvish`) |
| `ulpio pin <packages...>` / `ulpio unpin <packages...>` | Stops `update` from touching a package, or allows it again; with `update-scope all` it also takes the ID of an app Ulpio does not manage |
| `ulpio export [file]` | Exports the package list (TOML); `-` prints it on the screen; without a file, it uses the sync-path |
| `ulpio restore [file\|url]` | Installs what is missing from an exported list; without a value, it uses the sync-path |
| `ulpio config [key] [value]` | Shows or changes settings: `update-scope` (`ulpio`/`all`), `downloads`, `sync-path`, `language` (`auto`/`pt`/`en`) |
| `ulpio clean [--dry-run]` | Deletes the downloaded installers and the logs (those older than 30 days go away by themselves) |
| `ulpio repair winget [--force]` | Installs (or reinstalls, with `--force`) winget (App Installer) using Ulpio itself |
| `ulpio repair catalog` | Downloads the catalog index now (for example, after being offline; a corrupted index is also downloaded again automatically) |

In `install`/`update`/`remove`/`restore`/`repair`: `-y/--yes` (no confirmations) and `--dry-run` (only shows the plan); in `install`/`update`/`restore`, `--ignore-hash [IDs...]` (accepts a hash that differs from the catalog).

`list`, `outdated`, `search`, `info` and `history` take `--json`, for scripts. The fields, exit codes and files are in [docs/scripts.en.md](docs/scripts.en.md):

```powershell
ulpio outdated --json | ConvertFrom-Json | ForEach-Object id
```

To complete commands with Tab in PowerShell, add this to your `$PROFILE`:

```powershell
ulpio completions powershell | Out-String | Invoke-Expression
```

## Taps

A tap is a GitHub repository with recipes for packages that are not in the winget catalog:

```powershell
ulpio tap add someone/apps
ulpio install Someone.Tool
```

Nobody from winget or Ulpio reviews the recipes in a tap, so add only the ones you trust.

## Uninstalling Ulpio

Portable apps live inside the Ulpio folder: remove them first with `ulpio remove`. The other programs stay on the PC. Then:

```powershell
Remove-Item "$env:LOCALAPPDATA\ulpio" -Recurse
```

Finally, take `%LOCALAPPDATA%\ulpio\bin` off the user `Path`, in Settings > System > About > Advanced system settings > Environment Variables.

## License

[PolyForm Noncommercial 1.0.0](LICENSE.md). You may use, modify, fork and redistribute Ulpio for noncommercial purposes, keeping the license and the copyright notice. Commercial use needs permission from the author.

The source code is open to read and modify, but this is not an "open source" license by the OSI definition. The packages Ulpio installs have their own licenses.
