# Guide for testers

[Português](testers.md) | English

Thank you for testing Ulpio! It is a program manager for Windows: it installs, updates and removes programs from the terminal. We want to find out what breaks on different PCs before version 1.0.

**Time:** about 15 minutes for this guide. After that, if you can, use it day to day for two weeks.

**You need:** 64-bit Windows 10 or 11. Do not use a PC where a failure would get in the way of your work.

**Before you start:**

- Ulpio really installs, updates and removes programs. It shows the plan and asks first; with `--dry-run`, it only shows the plan;
- `ulpio.exe` has no digital signature yet, so Windows shows "Unknown publisher" when it asks for administrator permission;
- if your antivirus blocks something, **do not turn the protection off**: stop and report it.

## 1. Install

Open PowerShell (not as administrator) and run:

```powershell
irm https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1 | iex
```

Close the terminal, open another one and run:

```powershell
ulpio doctor
```

**Expected:** the last line says `All good`.

## 2. Install, update and remove

The example uses `jq`, a small program that does not ask for administrator rights. If you already use `jq`, skip this part.

```powershell
ulpio install jqlang.jq@1.7.1
```

Open another terminal:

```powershell
jq --version
ulpio unpin jqlang.jq
ulpio outdated
ulpio update jqlang.jq
jq --version
ulpio history
ulpio remove jqlang.jq
```

**Expected:** the first `jq --version` shows 1.7.1, and the second one a newer version. `history` shows the install and the update. At the end, `jq` is gone from the PC.

## 3. The programs you already have

```powershell
ulpio adopt --dry-run
```

**Expected:** a list of your programs that Ulpio recognizes. Nothing changes on the PC. Look for a name that is wrong, repeated or not on your PC: **this is what helps us most.**

If the list looks right and you want Ulpio to take care of these programs:

```powershell
ulpio adopt
ulpio update --dry-run
```

The second command only shows what would be updated. To update, run `ulpio update`. Save your work first, because some installers close the program.

## 4. A program you want

Find and install something you would really use, preferably one that asks for administrator rights:

```powershell
ulpio search <name>
ulpio install <ID>
```

**Expected:** at most one window asking for permission, and the program opens normally afterwards.

## 5. Tell us how it went

Tell us **even if everything worked**: knowing which Windows it worked on also helps.

- [Report the test](https://github.com/Ulpio/ulpio-cli/issues/new?template=teste.yml)
- [Report a problem](https://github.com/Ulpio/ulpio-cli/issues/new?template=problema.yml)

Issues are **public** and need a GitHub account. Before pasting the output of a command or a log, remove anything personal, such as your name in `C:\Users\...` and programs you would rather not show. If you prefer, send the report directly to the person who invited you.

The installer logs are in `%LOCALAPPDATA%\ulpio\logs`.

## Day to day

Run `ulpio update` whenever you want to update your programs. Tell us right away if:

- a program stops working or shows up twice in Windows;
- `ulpio list` shows something that is not true;
- Ulpio cannot update itself.

## Giving up

Ulpio does not lock you in: your programs stay on the PC, except the portable ones (such as `jq`), which live inside its folder. See [how to uninstall](../README.en.md#uninstalling-ulpio).
