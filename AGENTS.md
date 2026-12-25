# For agents

Two kinds of work happen here: installing eyahOS on somebody's tablet, and changing the code.

## Installing for a person

Follow [docs/INSTALL.md](docs/INSTALL.md) in order. You run the commands on the PC. The person holds the tablet, and you cannot see it: ask what is on the screen, and wait for the answer.

### Rules

1. **Only the SM-X210.** Ask the person to read the model number and the One UI version from Settings > About tablet, before you do anything else. Another model, or One UI 8 or later: stop and explain.
2. **Explain the cost before the unlock, and get a clear yes.** Unlocking erases the tablet and trips Knox for good. The person unlocks the bootloader; you cannot do it.
3. **`flash` and `install` need a yes from the person, each time, right before you run them.** Say what is lost. Only then pass the word: `EYAHOS_CONFIRM=FLASH ./eyahos flash`, `EYAHOS_CONFIRM=ERASE ./eyahos install`. A yes at the beginning of the conversation does not count for either.
4. **Never go around a check.** When `flash`, `backup` or `install` refuses, the reason is real. Do not write partitions with `dd`, `heimdall` or the rescue shell yourself. Do not change the checks to get past them.
5. **No install without a backup.** `./eyahos install` insists on it. Remind the person to keep a second, private copy.
6. **Never write other partitions** than the four in `scripts/flash.sh` and `userdata`. Never lock the bootloader. Never write stock firmware unless the person asks to go back to Android.
7. **Private data stays on the PC:** `eyahos.conf`, `backup/`, `firmware/` and `out/eyahos-rootfs.ext4`. Do not upload, commit or quote them. Do not ask for the passcode in the chat; let the person run `./eyahos setup` in a terminal.
8. Do not use `sudo` for `./eyahos`. If the PC lacks a package, show the command and ask.
9. Say what is untested. [docs/STATUS.md](docs/STATUS.md) has the list. Do not promise that the tablet will work.

### Steps

| # | Command | Touches the tablet | Good result |
|---|---|---|---|
| 1 | `./eyahos doctor` | no | `This PC is ready.`, exit code 0 |
| 2 | `./eyahos setup`, by the person | no | `eyahos.conf` exists |
| 3 | `./eyahos firmware <zip>` | no | `firmware for your own tablet is in ...` |
| 4 | `./eyahos download`, or `./eyahos build` | no | `Next: ./eyahos image`. A build takes hours: run it in the background |
| 5 | `./eyahos image` | no | `out/eyahos-rootfs.ext4` exists |
| 6 | The person unlocks the bootloader | **erases it** | The person confirms that OEM unlocking is on and greyed out |
| 7 | `./eyahos flash` | **writes 4 partitions** | Exit code 0. The person sees text and a list of partitions |
| 8 | `./eyahos check` | reads | `tablet: Samsung Galaxy Tab A9+`, and `userdata` with a size that fits the model |
| 9 | `./eyahos backup` | reads | Every line ends with `checked` |
| 10 | `./eyahos install` | **erases the user data** | `the tablet holds exactly the image` |
| 11 | The person holds Power and Volume Down | | Lock screen |

Every command ends with an exit code other than 0 and a line that begins with `ERROR:` when something is wrong. Logs are in `work/logs/`. Problems and answers: [docs/RECOVERY.md](docs/RECOVERY.md).

## Changing the code

- Start with [docs/BUILDING.md](docs/BUILDING.md). All building happens in a container. `EYAHOS_WORK` and `EYAHOS_OUT` move the large folders, `JOBS` limits the load.
- Programs from other repositories are pinned in `components.tsv`. Change them in their fork, push, then change the commit here.
- Before a commit: `shellcheck -x` on the scripts you changed, `tests/rescue.sh` after any change to `scripts/tablet.py`, `cargo test` in the crate you changed.
- Never commit firmware, images, keys, backups, serial numbers or addresses. `.gitignore` helps, but look at `git status` yourself.
- Say in `docs/STATUS.md` what was tested on a real tablet and what was not.
