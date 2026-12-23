# Game support, behaviour and known limitations

This page describes how Ichigo treats each supported game: when to run it, which arguments matter, what it changes and what can go wrong. It also lists the exit codes. It is written for people who use Ichigo. For command-line syntax, see the [README](../README.md#usage).

## Summary

| Game | ID | Method | Run when | `game_path` | Delays | FPS cap |
|---|---|---|---|---|---|---|
| Genshin Impact | `hk4e_global` | In-memory write to `GenshinImpact.exe` | Any time | No | Yes | None* |
| Honkai: Star Rail | `hkrpg_global` | Registry JSON | Before launch | No | No | 120 |
| Honkai Impact 3rd | `bh3_global` | Registry JSON | Before launch | No | No | None* |
| Wuthering Waves | `wuwa_global` | SQLite database and INI file in the game directory | Before launch, game closed | Yes | No | 120 |
| Petit Planet | `hyg_global` | In-memory write to `UnityPlayer.dll` of `PetitPlanet.exe` | Any time | No | Yes | 1000 |
| Zenless Zone Zero | `nap_global` | None | Any time | No | No | Built-in Unlimited |

\* Genshin Impact writes `60` on the first write when `target_fps >= 500`. Honkai Impact 3rd always maps such values to `60`.

**About the delays.** `refresh_delay_ms` and `init_delay_ms` apply only to Genshin Impact and Petit Planet.

- A non-zero `refresh_delay_ms` is clamped to the range 10–60000 ms. `0` means "apply once".
- `init_delay_ms` is capped at 600000 ms. It is one wait before the first scan, not a second scan: after it, detection retries every 500 ms for 20 s.
- **Recommended for both games: `refresh_delay_ms` 200, `init_delay_ms` 5000.** The refresh is what keeps the values in place when the game resets them. The init delay only avoids scanning a process that is still starting and adds 5 s to the detection window. Both games run the same session code, so one command-line shape fits both (see [ADR 0008](adr/0008-one-timing-profile-and-vsync-scope.md)).

## Genshin Impact (`hk4e_global`)

**What it does**

- Waits for `GenshinImpact.exe`, finds the FPS variable through a code signature (a fixed byte pattern in the game's code) and writes the requested value.
- Retries detection for up to 20 seconds after the initialization delay. The game's code is only readable once it has unpacked itself, and Proton start-up times vary.
- With `refresh_delay_ms > 0`, re-applies the FPS value until the game exits.
- Stops when the game closes, or after 50 consecutive memory-access failures.

**Known limitations**

- Game updates may break the signatures in `src/engine/fps_locator.rs`. A failed detection is safe: no memory is written.
- Two instructions are accepted after the setter call: `mov` (game 7.3, taken from KeqingUnlock) and `cmp byte` (earlier builds). The `mov` form is covered by unit tests against a synthetic image, not yet verified on the real game.
- Only the global client is supported. `YuanShen.exe` is not.
- Ichigo must run in the same Wine prefix and wineserver (the Wine background process that manages a prefix) as the game. See [PROTON.md](PROTON.md).
- Use `--wait-timeout` if you start Ichigo well before the game.
- The in-game FPS menu may not show the real value.
- Modifying process memory is the most intrusive method Ichigo uses. See the [disclaimer in the README](../README.md#disclaimer).

## Petit Planet (`hyg_global`)

**What it does**

- Waits for `PetitPlanet.exe`, then for its `UnityPlayer.dll` to be loaded. Finds Unity's `targetFrameRate` (a global integer) through code signatures in that module and writes the requested value.
- Limits the value to **10–1000**: lower requests are raised to 10, higher ones lowered to 1000.
- With `--disable-vsync`, also keeps VSync off in the two places Unity stores it: the `vSyncCount` of the active quality level and the sync interval of the graphics device. Unity waits for the longer of "one VSync interval" and "one frame at `targetFrameRate`", so this is what lets the frame rate go above the monitor's refresh rate. Without the flag VSync is left as the game set it.
- Retries detection for up to 20 seconds after the initialization delay, because `UnityPlayer.dll` may not be loaded yet when the process appears.
- With `refresh_delay_ms > 0`, re-applies the values (VSync included) until the game exits. Use it: the game sets VSync again when it loads into the world, so a single write is not enough for `--disable-vsync`.
- Stops when the game closes, or after 50 consecutive memory-access failures.

**Known limitations**

- **Verified on the real game** (confirmed working by the Ichigo maintainers). The signatures and offsets come from petit-fps-unlocker, written for game version 1.0.0 (Unity 2022.3.43f1); the unit tests run against a synthetic `UnityPlayer.dll`. After a game update, report results with the [validation report template](../.github/ISSUE_TEMPLATE/game_build_validation_report.md).
- A game update may break the signatures in `src/engine/unity_locator.rs`. A failed detection is safe: nothing is written (exit code `4`; exit code `3` if `UnityPlayer.dll` never loaded).
- The VSync part is optional: if its signatures are not found, the frame rate is still applied and a warning is logged.
- Ichigo does not restore VSync. The values stay as written until the game changes them or exits.
- Ichigo must run in the same Wine prefix and wineserver as the game. See [PROTON.md](PROTON.md).
- The in-game FPS setting may not show the real value.
- Modifying process memory is the most intrusive method Ichigo uses. See the [disclaimer in the README](../README.md#disclaimer). The upstream project reports that the game's kernel anti-cheat drivers were not loaded in version 1.0.0; that is their observation, not something Ichigo checks.
- Not offered, compared with petit-fps-unlocker: a lower frame rate while the window is in the background, and an "unlimited" setting (use `1000`).

## VSync (`--disable-vsync`)

The option is accepted for every game, so a launcher can pass the same options everywhere, but only **Petit Planet** acts on it. The other games ignore it (logged with `-v`). A game gets VSync control only after its method is checked against the real game:

- Genshin Impact: would need signatures for the game's own VSync state, which are not derived or tested.
- Star Rail and Honkai Impact 3rd: VSync would be a field of the settings blob, but its name has not been checked against a real registry value.
- Wuthering Waves: not checked against the game's database or INI.
- Zenless Zone Zero: nothing is changed.

Adding a game means extending `GameId::reads_vsync_option` together with its implementation; a test fails until the two agree.

## Honkai: Star Rail (`hkrpg_global`)

**What it does**

- Patches the `FPS` field in the registry key `HKCU\Software\Cognosphere\Star Rail`, in the value `GraphicsSettings_Model_h<hash>`.
- Caps FPS at **120**.
- Preserves JSON formatting details, including key order and a trailing NUL character.

**Known limitations**

- Launch the game once with the **Custom** graphics preset first, so the value exists.
- Run Ichigo before launching the game. Changing graphics settings in game may overwrite the patched value.
- Under Wine, use the game's own prefix.

## Honkai Impact 3rd (`bh3_global`)

**What it does**

- Patches the existing `TargetFrameRateForInLevel` and `TargetFrameRateForOthers` fields in `PersonalGraphicsSettingV2_h<hash>`, under `HKCU\Software\miHoYo\Honkai Impact 3rd`.
- Maps `target_fps >= 500` to `60`.

**Known limitations**

The limitations are the same as for Star Rail:

- The registry value must already exist.
- Ichigo must run before the game starts.
- Changing settings in game may revert the patch.

## Wuthering Waves (`wuwa_global`)

**What it does**

- Requires `<game_path>` to point to the directory that contains `Client/`.
- Patches two files:
  - `Client/Saved/LocalStorage/LocalStorage.db`
  - `Client/Saved/Config/WindowsNoEditor/GameUserSettings.ini`
- In the database, sets `CustomFrameRate`, replaces `MenuData` and `PlayMenuInfo`, and installs the `prevent_custom_frame_rate_update` trigger. In the INI file, updates `FramePace`.
- Caps FPS at **120**.
- Creates a one-time backup next to each file, named `*.berry.bak`.

**Known limitations**

- **It resets the graphics menu presets.** To get your previous choices back, restore the original database from its `.berry.bak` file.
- The game must have run at least once, and it must be **closed** while Ichigo patches. If the database is locked, Ichigo waits up to 10 seconds.
- The trigger handles `UPDATE` statements only. It does not protect against a row being replaced through `DELETE` plus `INSERT`.
- Because it edits plain SQLite and INI files, it also works natively on Linux. The intended use is still inside the game's prefix.

## Zenless Zone Zero (`nap_global`)

The game already has an **Unlimited** FPS option. Ichigo accepts the ID and exits successfully without changing anything.

## Not supported

Ichigo supports only the games listed on this page. See also the Genshin Impact note about `YuanShen.exe` above.

## Reverting Wuthering Waves

`ichigo-unlock revert wuwa_global <game_path>` removes the database trigger that keeps the FPS value locked, so the game can change its frame rate again. It keeps the stored values and does not restore any backup. For other games it exits with code `2`, because they leave nothing persistent behind.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Success, or nothing to do |
| `1` | Runtime error (I/O, Win32, database or JSON), or access to a running game's memory was lost |
| `2` | Invalid usage |
| `3` | File, registry value or process not found, or a timeout |
| `4` | Memory signature not found |
| `5` | The game exited before Ichigo finished (no dialog is shown) |
