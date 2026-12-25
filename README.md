<div align="center">

<img src="assets/logo.svg" width="128" alt="justCNC logo: a mill cutting through wood">

# justCNC

**From an STL to finished G-code, on Mac and Linux.**<br>
Reliefs, pockets, cut-outs and V-carving for 3-axis CNC routers, on both sides of the block.

[![Build](https://github.com/cdorfer/justCNC/actions/workflows/build.yml/badge.svg)](https://github.com/cdorfer/justCNC/actions/workflows/build.yml)
[![License: GPL v3 or later](https://img.shields.io/badge/license-GPL--3.0--or--later-e2a052)](LICENSE)
![Runs on macOS and Linux](https://img.shields.io/badge/runs%20on-macOS%20%7C%20Linux-4b5a5e)
![Made with Rust](https://img.shields.io/badge/made%20with-Rust-4b5a5e)

[Get it](#get-it) · [Use it](#use-it) · [Before cutting wood](#before-cutting-wood) · [Shortcomings](#shortcomings)

<img src="docs/simulation.gif" width="760" alt="Simulation: the back is engraved, the block is turned over, and a mountain is roughed and finished">

*One hour of milling in a few seconds: engrave the back, turn the block over, rough and finish the front.*

</div>

> **Early version.** It has been tested in simulation, but its G-code has not been confirmed on a real machine, and the Mac version has not been tried on a real Mac. Please read [Shortcomings](#shortcomings) and [Before cutting wood](#before-cutting-wood) first.

## What it does

justCNC is a native desktop app written in Rust. It was made for jobs like a mountain relief with an engraving on the back.

<table>
<tr>
<td width="50%"><img src="docs/design.png" alt="A mountain STL inside the block"><br><b>See the model in the block.</b> Add STLs, SVGs, text and shapes to either side. Set the size, the material and the zero point for each side.</td>
<td width="50%"><img src="docs/toolpaths.png" alt="Roughing toolpath over the mountain with its options"><br><b>Toolpaths with the options you need.</b> Facing, 3D roughing and finishing, pockets, cut-outs with tabs, V-carving. As lines, crosswise or rings.</td>
</tr>
<tr>
<td><img src="docs/back.png" alt="V-carved inscription on the back of the block"><br><b>Both sides of the block.</b> Turn it over with the mouse. justCNC warns if front and back come too close.</td>
<td><img src="docs/gcode.png" alt="G-code next to the block with the selected position marked"><br><b>Look into the G-code.</b> Sort and filter lines by X, Y and Z, see each position on the block, and edit lines after a warning.</td>
</tr>
</table>

- **Simulation** of the whole job in machine time, compared with the STL.
- **Checks** for cuts that are too deep, thin spots, and start depths that are not true.
- **Output** for SMC5D-P32, GRBL and LinuxCNC/Mach.
- **Tool library** with own cutting values for each material.
- **Languages:** English and German.

## Get it

**Ready-made:** open the *Actions* tab on GitHub, choose the latest successful *Build* and download from *Artifacts*. This needs a GitHub login, and GitHub deletes the files after a while.

- **Mac** (macOS 12 or later, Apple and Intel processors): unpack `justCNC-mac.zip` and drag the app into Applications. It is not signed by a registered developer, so macOS blocks it at first. Allow it under *System Settings > Privacy & Security > Open Anyway*.
- **Linux** (64-bit Intel/AMD): unpack the `.tar.gz` and start `justcnc`. It needs a Vulkan or OpenGL driver.

**Build it yourself:** install Rust from https://rustup.rs, then run `./make-mac-app.sh` on a Mac or `./make-linux-package.sh` on Linux. The result is in `target`.

## Use it

1. **Setup:** size and material of the block, how you turn it over, and the zero point for each side.
2. **Design:** add STLs, SVGs, text and shapes, or drop files on the window. Red parts of an STL stick out of the block.
3. **Toolpaths:** add them in cutting order. Results update by themselves after every change. Under **Movement** you choose how the tool runs:
   - *Pattern:* lines at any angle, crosswise (3D only), or rings inwards or outwards.
   - *Cut direction:* either way, climb only or conventional only.
   - *Area* (3D only): the whole block, the STL only, or inside a shape on the same side.
   - *Ramp angle:* goes into the material at a slant instead of straight down.
   - *Start depth* says that everything above it is already gone. justCNC warns if it is not.
   - *Last pass* (pockets and cut-outs) keeps a thin layer on the walls for one final pass at full depth.
4. **Simulate:** plays the whole job in machine time, back side first. Drag the timeline to jump, press Space to pause.
5. **Export:** one file per toolpath, numbered back side first. Broken toolpaths cannot be exported. **Rename** gives a file your own name. **View G-code** shows every line with its position: click X, Y, Z or Line to sort, set limits to filter, step through with the arrow keys and see the place on the block. After a warning you can edit lines; the file is then compared with the calculated toolpath. Edits belong to exactly one calculated file, so make them last.

- You work on the side of the block that faces you. Drag the block right over to reach the other side, or click one of its items in a list.
- Drag turns the block, double-click straightens the view, Shift-drag or right-drag moves it, scroll zooms.
- Cut the back first. Facing it makes the block thinner for the front, and justCNC allows for that.
- The zero point only shifts the G-code. Positions in the app are measured from the front left corner of the block.
- **Settings** holds the language (English or German), your materials, your machine's speeds, and what new projects start with.
- Rapid speed and acceleration only affect time estimates and the simulation. Copy them from your controller for better times.
- A tool has standard cutting values, and own values for single materials if you set them in the tool library. Changing the block's material adapts all toolpaths that still use library values.
- The tool library saves by itself, on the Mac in `~/Library/Application Support/justCNC/`, on Linux in `~/.config/justCNC/`. Toolpaths keep the values they were made with.

## Before cutting wood

For every new kind of job, run the file in the air first, then in foam. You are responsible for what your machine does.
Keep a hand on the emergency stop. The app does not know your machine, your clamps or your tool holder.

## Shortcomings

**Not proven yet**

- No file from this app has been confirmed on a real machine. The SMC5D-P32 profile is modelled on files that another program wrote for this controller. The GRBL and LinuxCNC/Mach profiles are untested.
- The Mac version is built automatically, but nobody has reported trying it on a real Mac.
- Time estimates depend on the rapid speed and acceleration in Settings. The preset values are guesses.

**Toolpaths**

- 3 axes only. No undercuts, no 4th axis, no turning.
- No rest machining: a smaller tool does not know what a larger one left and cuts the whole area again.
- No drilling cycles, no thread milling, no adaptive clearing. The load on the tool rises in corners and narrow spots.
- 3D toolpaths only follow lines or rings seen from above. On steep walls this leaves larger ridges than on level areas.
- Pockets and 3D roughing plunge straight down unless you set a ramp angle. 3D finishing always plunges straight down.
- 3D models are cut from the front only. The back can have facing, pockets, cut-outs and V-carving.
- No automatic nesting, and no choice of where the holding tabs sit.

**Simulation**

- It knows the cutting part of the tool, but not the shank, holder, clamps, table or machine limits.
- It works on a grid, usually of 0.1 mm. Finer details are not shown exactly.

**Files**

- No DXF, STEP, OBJ or 3MF import.
- SVG import uses filled shapes only. Convert strokes and text to paths first.
- A project stores where its STL files are, not the files themselves. Moving them breaks the link.
- G-code arcs are read in the I/J form only. Output uses straight lines only, so files with curves get long.
- Hand edits belong to exactly one calculated file. After any change to the toolpath they have to be made again.

**Program**

- No undo.
- No Windows version yet. The code compiles for it, but the tool library and settings would not be saved.
- The Linux version uses X11. On Wayland it needs XWayland.
- The Mac app is not signed, so macOS warns when you open it for the first time.

## Code

| File | Job |
|---|---|
| `src/grid.rs` | Height maps and tool contact |
| `src/ops.rs`, `src/vcarve.rs` | Toolpaths |
| `src/sim.rs` | Material removal, gouge check, time estimate |
| `src/settings.rs` | Settings and how they are stored |
| `src/lang.rs` | All interface texts and their translations |
| `src/player.rs` | Simulation playback |
| `src/gcode.rs` | Controller profiles, writing and reading G-code |
| `src/listing.rs`, `src/viewer.rs` | G-code viewer, editing and its checks |
| `src/worker.rs` | Background recalculation |
| `assets/` | Logo, drawn in `logo.svg` |
| `src/app.rs`, `src/view.rs` | Interface and 3D view |

## Tests

`cargo test --release` checks toolpaths, G-code and the interface. It needs the DejaVu fonts and a graphics driver; a software driver is enough, but slow.
One test compares with real jobs from another program. Those files are private, and the test is skipped without them.

The pictures above come from the real app, with a computed mountain: `JUSTCNC_PICTURES=folder cargo test --release --test pictures -- --ignored`.

## License

Copyright 2026 Christian Dorfer

justCNC is free software under the [GNU General Public License](LICENSE), version 3 or later. It comes without any warranty.

- You may use it for anything, also in a business. What you make with it, including the G-code and the milled parts, is yours.
- You may change it and pass it on, also for money. Whoever gets a copy from you must get the source code under this same license, including your changes.

The libraries justCNC is built on have their own licenses, listed in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt). Both packages contain the list; on the Mac it is inside the app, under *Show Package Contents > Contents > Resources*. Run `./licenses.py` after changing or updating libraries.
