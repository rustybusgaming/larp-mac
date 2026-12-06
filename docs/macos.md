# Running larp on macOS

larp is a Windows program. It runs the title's own x86-64 code inside its process and draws through Direct3D 12. There is no native macOS build yet; one has been started, but it will be a long time before it can play anything ([native-macos-port.md](native-macos-port.md)). On a Mac, `larp.exe` runs under **Wine**:

- **D3DMetal** (Apple's, free with the Game Porting Toolkit) turns D3D12 into Metal.
- **Rosetta 2** runs the x86-64 code on Apple silicon.

The `mac/` folder in this repository has launchers that do for a Mac what `configure.cmd`, `series-s.cmd` and `series-x.cmd` do on Windows.

> [!WARNING]
> **Untested on real hardware.** This path has not yet been run through to gameplay on a Mac. The launchers and larp's macOS checks are written for it, but whether the game renders depends on D3DMetal. Please report what you see (see [Reporting](#reporting-what-you-see)).

---

## 1. What you need

| | Needed | Why |
|---|---|---|
| **Mac** | Apple silicon (M1 or later) | D3DMetal runs only on Apple silicon. Intel Macs have no D3D12 path that larp can use. |
| **macOS** | **macOS 27 or later** | larp requires D3D12 **enhanced barriers** (`D3D12_OPTIONS12.EnhancedBarriersSupported`, `ID3D12Device10`, `ID3D12GraphicsCommandList7`). D3DMetal 4 (Game Porting Toolkit 4) is the first D3DMetal reported to offer them, and it needs macOS 27. With D3DMetal 3 (macOS 26 and earlier) larp starts, finds no usable D3D12 device and draws nothing. |
| **Rosetta 2** | Installed | It runs the title's x86-64 code and translates AVX2 (macOS 15 and later), which the title is built for. |
| **Wine with D3DMetal 4** | Free: the Game Porting Toolkit app from Homebrew, with D3DMetal 4 from Apple's free download. No CrossOver needed. | See step 3. |
| **A Wine with memory placeholders** | Checked by larp at start | larp maps the title's memory with `VirtualAlloc2`/`MapViewOfFile3` placeholders. Older Wines lack them; larp then says so (`[advisor] ... has no memory placeholders`). |
| **Memory** | 16 GB minimum, 32 GB or more for Series X mode | A Mac's memory is shared by the CPU and GPU, like the console's. |
| **The Larp package and your game files** | The same as on Windows | See [setup-and-quickstart.md](setup-and-quickstart.md). |

Ray tracing in D3DMetal needs an M3 or later. It is off unless you turn it on (`LARP_MAC_RAYTRACING=1`, see [section 4](#4-options)).

---

## 2. One-time setup

### Step 1: Install Rosetta 2

In Terminal:

```bash
softwareupdate --install-rosetta --agree-to-license
```

### Step 2: Put the Larp package and the launchers together

1. Extract the base Larp package as on Windows, and put the `larp.exe` you want in `Larp/bin/`. To build one from this repository without a Windows PC, see [section 6](#6-building-larpexe-without-a-windows-pc).
2. Copy these five files from this repository's [`mac/`](../mac) folder into your `Larp` folder, beside `series-s.cmd` (not `build-larp-exe.sh`, which builds from the repository and stays there):
   - `larp-mac.sh`
   - `configure.command`
   - `series-s.command`
   - `series-x.command`
   - `install-d3dmetal.sh`

   ```text
   Larp/
   ├── configure.cmd          (Windows)
   ├── series-s.cmd           (Windows)
   ├── configure.command      (macOS: choose the game folder)
   ├── series-s.command       (macOS: play as Series S)
   ├── series-x.command       (macOS: play as Series X)
   ├── larp-mac.sh            (what the .command files run)
   ├── install-d3dmetal.sh    (macOS: put D3DMetal 4 in the Wine, once)
   ├── options.ini
   └── bin/
       ├── larp.exe
       ├── shader-replace/
       └── fsr/
   ```

3. macOS blocks scripts downloaded from the internet. Clear that once, and make the files runnable. In Terminal, with your own path:

   ```bash
   xattr -dr com.apple.quarantine ~/Games/Larp
   ```

   ```bash
   chmod +x ~/Games/Larp/*.command ~/Games/Larp/*.sh
   ```

### Step 3: Install Wine with D3DMetal 4 (free)

1. If you don't have [Homebrew](https://brew.sh), install it.
2. Install the Game Porting Toolkit app, a free build of Apple's toolkit with its Wine and D3DMetal:

   ```bash
   brew install --cask gcenx/wine/game-porting-toolkit
   ```

   It goes to `/Applications/Game Porting Toolkit.app`. If macOS then says the app is damaged or can't be opened, run:

   ```bash
   xattr -dr com.apple.quarantine "/Applications/Game Porting Toolkit.app"
   ```

3. That app comes with an older D3DMetal, so put D3DMetal 4 in it:
   1. Download **Game Porting Toolkit 4** from [Apple's developer downloads](https://developer.apple.com/games/game-porting-toolkit/). It's free, but needs a sign-in with an Apple account.
   2. Open the `.dmg`.
   3. Run `install-d3dmetal.sh`, which step 2 put in your Larp folder:

      ```bash
      ~/Games/Larp/install-d3dmetal.sh
      ```

   The script finds the opened toolkit in `/Volumes` and the app in `/Applications`. It saves every file it replaces in `lib.before-d3dmetal-<date>` inside the app, copies the toolkit's `redist/lib` in as Apple's toolkit README describes, and prints the D3DMetal version before and after. To undo:

   ```bash
   ~/Games/Larp/install-d3dmetal.sh --restore
   ```

   Updating the app with `brew upgrade` puts its own D3DMetal back, so run the script again afterwards.

The launcher finds the app on its own. It uses its own Wine prefix, `~/Library/Application Support/larp/wineprefix`, unless you name another with `LARP_WINEPREFIX`. On every start it prints the Wine version and the D3DMetal version it found, and warns if D3DMetal is older than 4.

> [!NOTE]
> **Is this app's Wine new enough?** Not known yet: its Wine may be older than larp needs. larp checks at start for the memory placeholders it maps the title's memory with. If you see `[advisor] ... has no memory placeholders`, this Wine is too old for larp: please report it (see [Reporting](#reporting-what-you-see)) with the Wine version the launcher printed.
>
> A newer free Wine with D3DMetal would be the way out. [Sikarugir](https://sikarugir.com) wrappers have newer Wine engines, but they turn D3DMetal on through their own launcher, which these scripts don't drive yet.

**Other Wines.** Any Wine whose `lib/external` holds D3DMetal 4 works through `LARP_WINE=/path/to/wine64`; `install-d3dmetal.sh --wine /path/to/wine64` puts D3DMetal 4 in one. A plain Wine (Homebrew `wine-stable` and the like) has no D3DMetal. Its D3D12 goes through vkd3d and Vulkan on MoltenVK, which larp is not expected to run on. Whisky is discontinued, but the launcher still finds its Wine.

<details>
<summary><b>If you already have CrossOver</b> (optional, not needed)</summary>

The launcher uses CrossOver when it's installed, in a bottle named `Larp`, or the one `LARP_BOTTLE` names. To use the free app instead while CrossOver is installed, set `LARP_WINE="/Applications/Game Porting Toolkit.app/Contents/Resources/wine/bin/wine64"`.

1. Make a bottle named **`Larp`**: **Bottle > New Bottle**, type **Windows 10 64-bit**. If you skip this, the launcher makes it for you the first time.
2. In the bottle's **Advanced Settings**, set the **graphics backend** to **D3DMetal**. The launcher also asks for it with `CX_GRAPHICS_BACKEND=d3dmetal`.
3. If your CrossOver ships D3DMetal 3, download and open Game Porting Toolkit 4 as in the free route above, then put D3DMetal 4 in:
   1. Quit CrossOver.
   2. Rename `/Applications/CrossOver.app/Contents/SharedSupport/CrossOver/lib64/apple_gptk/external` to `external.old`, so the change can be undone.
   3. Copy the toolkit's whole `redist/lib/external` folder, with `D3DMetal.framework` and `libd3dshared.dylib` in it, in its place. Swap the whole folder, not single files: its contents belong together.
   4. Check the version: `D3DMetal.framework`'s `Info.plist` should say 4.0.

   CodeWeavers does not support a CrossOver changed this way. A CrossOver update puts its own D3DMetal back.

</details>

### Step 4: Choose the game folder

Double-click **`configure.command`**. Choose your unpacked game folder, the one with `game_scarlett_master.exe` and the `.rpf` files. The choice is saved in `Larp/mac-game-dir.txt`. The window then shows what will run: Wine and D3DMetal versions, paths and console.

---

## 3. Playing

Double-click **`series-s.command`** or **`series-x.command`**:

| Mac memory | Launcher |
|---|---|
| 16–24 GB | `series-s.command` |
| 32 GB or more | `series-x.command` |

`larp-mac.sh` on its own, with no `--console`, picks by memory the same way.

The first start compiles every pipeline, and D3DMetal converts every shader to Metal. This takes much longer than on a Windows PC. **Input is held until the counter at the top of the window reaches 100%**, as on Windows. Later starts use the cache in `Larp/cache`.

The launcher sets:

| Variable | Value | Why |
|---|---|---|
| `ROSETTA_ADVERTISE_AVX` | `1` | Rosetta then reports AVX/AVX2 to CPUID. Code that checks for AVX2 first takes its fast paths. |
| `WINEMSYNC`, `WINEESYNC` | `1` | Fewer round trips to wineserver for the title's many waits. |
| `WINEDEBUG` | `-all` | No Wine debug output. |
| `CX_GRAPHICS_BACKEND` | `d3dmetal` | CrossOver only: D3D12 from D3DMetal. |
| `LARP_CACHE_DIR`, `LARP_DATA_DIR` | `Larp/cache`, `Larp/data` | As `series-s.cmd` sets them. Saves are in `Larp/data`. |
| `LARP_SHADER_REPLACE`, `LARP_FSR_PATH` | `Larp/bin/shader-replace`, `Larp/bin/fsr` | As on Windows. |
| `LARP_DS_TRIGGERS` | `1` | As `launch.ps1` sets it. |

`LARP_DLSS_PATH` is left unset because DLSS needs an NVIDIA GPU. Any variable you set yourself wins over these.

Wine's output also goes to `Larp/logs/mac-launch.log`. larp's own logs are in `Larp/logs/` as on Windows.

---

## 4. Options

Set these in Terminal before the launcher, for example:

```bash
LARP_MAC_HUD=1 ~/Games/Larp/series-s.command
```

| Variable | Default | What it does |
|---|---|---|
| `LARP_BOTTLE` | `Larp` | The CrossOver bottle to run in. Same as `--bottle NAME`. |
| `LARP_WINE` | found | The `wine`/`wine64` program to use. Same as `--wine PATH`. |
| `LARP_WINEPREFIX` | `~/Library/Application Support/larp/wineprefix` | The prefix for a Wine other than CrossOver. |
| `LARP_HOME` | the script's folder | The Larp folder, the one with `bin/larp.exe`. |
| `LARP_GAME_DIR_MAC` | from `mac-game-dir.txt` | The game folder, as a macOS path. |
| `LARP_MAC_RAYTRACING` | `0` | `1` turns on D3DMetal's ray tracing (`D3DM_SUPPORT_DXR=1`, M3 or later). |
| `LARP_MAC_HUD` | `0` | `1` shows Apple's Metal performance HUD (`MTL_HUD_ENABLED=1`). |
| `LARP_MAC_BACKEND` | `d3dmetal` | CrossOver's graphics backend for the run. |

Every `LARP_*` variable from [environment-variables.md](environment-variables.md) works too, for example `LARP_PIPELINE_WAIT_MS=8`.

`larp-mac.sh` also takes these:

- `--check` shows what would run and runs nothing.
- `--configure` asks for the game folder again.
- `--larp ARGS...` runs `larp.exe` with other arguments, for example:

  ```bash
  ~/Games/Larp/larp-mac.sh --larp zip-logs
  ```

  ```bash
  ~/Games/Larp/larp-mac.sh --larp config
  ```

Arguments after the options go to `larp.exe run`, for example:

```bash
~/Games/Larp/larp-mac.sh --console series-s --stream-budget 2500
```

---

## 5. What does not work on a Mac

| Feature | On a Mac |
|---|---|
| DLSS, DLSS Frame Generation, Reflex, `nv-profile`, MFGUnlocker, Aftermath | NVIDIA only. Not available. |
| AMD Anti-Lag 2 | AMD only. Not available. |
| FSR, XeSS | Their DLLs run on D3D12 compute. Untested under D3DMetal. |
| HDR10 (`LARP_HDR`) | Untested. |
| DualSense, keyboard and mouse | Through Wine's HID and raw input. Untested. Close Steam if it grabs the controller. |
| `mods/` (`.dll`, `.asi`) | Windows DLLs load under Wine. Untested. |

The startup advisor's NVIDIA shader-heap and XMP/EXPO checks are skipped on a Mac. It checks Rosetta instead.

---

## 6. Building larp.exe without a Windows PC

Two ways: build it on your Mac from this repository, or download the one GitHub builds.

### On your Mac

[`mac/build-larp-exe.sh`](../mac/build-larp-exe.sh) cross-compiles `larp.exe` on the Mac. It needs [Homebrew](https://brew.sh) and [Rust](https://rustup.rs) (install Rust with the command on rustup.rs, then open a new Terminal window). It installs the rest itself: `llvm`, `lld`, `cmake` and `ninja` with Homebrew, and `cargo-xwin` with cargo.

From your clone of this repository, giving your Larp folder:

```bash
mac/build-larp-exe.sh --install ~/Games/Larp
```

`--install` copies `larp.exe` and the compiled replacement shaders into the Larp folder's `bin/`. Without it they stay in the repository, in `target/x86_64-pc-windows-msvc/release/larp.exe` and `target/shader-replace/`.

The first build takes a while:

- **The Windows SDK.** `cargo-xwin` downloads Microsoft's Windows SDK and C runtime to link against. They are under Microsoft's license, which the script asks you to accept ([the license](https://go.microsoft.com/fwlink/?LinkId=2086102); `--accept-license` accepts it without asking).
- **dxc.** Microsoft's shader compiler has no Mac release, so the script builds it from Microsoft's source, once, into `~/Library/Caches/larp`. That is most of the first build's time: on GitHub's Apple silicon runner, dxc took 11 minutes of the 17 the whole first build took. It keeps only dxc and its library there, about 35 MB. To use a dxc you already have, set `DXC=/path/to/dxc`.

Later builds reuse both and only compile what changed. After `git pull`, run the same command again.

### On GitHub

This repository's GitHub Actions workflow, [`.github/workflows/build-windows.yml`](../.github/workflows/build-windows.yml), builds `larp.exe` on a Windows runner on every push. To get it:

1. Open the repository's **Actions** tab.
2. Open the latest **Build larp.exe** run.
3. Download the **larp-exe** artifact.
4. Put its `larp.exe` in `Larp/bin/`. It also has the compiled `shader-replace/` folder, if you want the repository's replacement shaders over the package's.

[`.github/workflows/build-on-mac.yml`](../.github/workflows/build-on-mac.yml) runs `mac/build-larp-exe.sh` on a Mac runner whenever the script or the shaders change, so the Mac build is tested too.

---

## 7. Troubleshooting

| What you see | What to do |
|---|---|
| `host device: no D3D12 device` and a `macOS: larp needs a D3D12 device with enhanced barriers...` line | The D3D12 in use lacks enhanced barriers. Put D3DMetal 4 in the Wine (step 3) on macOS 27 or later. With CrossOver, also set the bottle's graphics backend to D3DMetal. |
| `[advisor] The CPU reports no AVX2...` | Start through the launchers, which set `ROSETTA_ADVERTISE_AVX=1`, or set it yourself. |
| `[advisor] macOS 14 under Rosetta 2...` | Rosetta translates AVX2 only from macOS 15. Update macOS. |
| `no bin/larp.exe beside this script` | Put the `mac/` files in the Larp folder itself, or set `LARP_HOME`. |
| `no replacement shaders: none of these folders exists` | The Larp package is incomplete: `bin/shader-replace/` is missing. |
| `"configure.command" cannot be opened` | Run the `xattr` and `chmod` commands of step 2, or right-click the file and choose **Open**. |
| `no Wine found` | Install the free Game Porting Toolkit app (step 3), or set `LARP_WINE`. |
| `D3DMetal     : 3.x. warning: larp needs D3DMetal 4 or later` | Run `install-d3dmetal.sh` with Game Porting Toolkit 4 opened (step 3). |
| `[advisor] ... has no memory placeholders` | This Wine is too old for larp's memory mapping. See the note in step 3, and report it. |
| Very long first start | Expected: every pipeline is compiled and converted to Metal once. Do not delete `Larp/cache` between runs. |
| Crashes and exit codes | [troubleshooting-and-crashes.md](troubleshooting-and-crashes.md) applies too. The NVIDIA and AMD rows do not. |

### Reporting what you see

Run:

```bash
~/Games/Larp/larp-mac.sh --larp zip-logs
```

Attach the zip from `Larp/logs/` and `Larp/logs/mac-launch.log`. Include:

- Your Mac model and chip
- Your macOS version
- Which Wine (the Game Porting Toolkit app, CrossOver, other) and the Wine and D3DMetal versions the launcher printed
- Whether you used `series-s` or `series-x`

larp's log names the system it found, for example `host system: Wine 11.0 on Darwin 26.0.0 (macOS 27)`.
