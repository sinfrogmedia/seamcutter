# SeamCutter

Paint a 3D model, then slice it into pieces you can print. A free Windows app for STL,
3MF and GLB files, written in Rust.

![A plain model gets painted, then comes apart into 5 parts by color](docs/demo.gif)

*Painting is sped up, and waiting is trimmed.*

- **Paint** with a click that fills up to the edges of the shape, or by hand with a brush
- **Slice** flat at any angle, or along a line you draw
- **Detach** a head, an arm or a shoe by clicking it
- **Join** the pieces with glue, pegs, dowels or a recess
- **Check** whether the pieces will print, and turn them to need less support
- **Export** closed solids as one 3MF with its colors, or as separate STLs

**[Read the full guide](https://github.com/sinfrogmedia/seamcutter/blob/main/docs/GUIDE.md)**, or print the
[cheat sheet](https://github.com/sinfrogmedia/seamcutter/blob/main/docs/cheat-sheet.pdf)
with all keys. In the program, press F1.

## Installing

Download `SeamCutter-Setup.exe` from the
[latest release](https://github.com/sinfrogmedia/seamcutter/releases/latest) and run it.
It needs Windows 10 or 11, 64-bit. The program isn't signed, so Windows may warn about
it the first time.

It installs to `C:\Program Files\SeamCutter`, or any folder you choose. Your projects are
saved in the `Projects` folder in there, unless you pick another place. To remove it, use
**Installed apps** in the Windows settings; that leaves your projects alone.

Without installing: unpack `SeamCutter-windows.zip` and run `SeamCutter.exe`.

### Updates

At the start SeamCutter asks GitHub whether there is a newer version. If so, an
**Update** button appears at the top right; nothing is downloaded until you
press it, and it takes effect the next time you open the program. In Program Files,
Windows asks for your OK first. Click the
version number there to check by hand or to turn this off. Nothing about you or
your models is sent.

## Quick start

1. Drop a model onto the window.
2. In **Seam Painter**, pick a color and the **Fill** tool, and click the areas to paint.
   Hold Ctrl and scroll to fill more or less.
3. In **Seam Cutter**, choose **Detach** and click a part, or use **Flat** to slice
   straight through. Then press the orange button.
4. Press **Export**, and save the pieces or open them in your slicing program.

Drag to turn the model, Shift+drag to move it, and scroll to zoom. Ctrl+Z takes back
every step.

| | |
| --- | --- |
| ![Clicks fill the shirt, the pants and the arm of a figure](docs/painter.gif) | ![Clicking the shoes and the head of a figure, and slicing them off](docs/detach.gif) |
| Seam Painter | Seam Cutter |

The guide has the rest: [every tool](https://github.com/sinfrogmedia/seamcutter/blob/main/docs/GUIDE.md#seam-painter-give-it-color),
[which joint to pick](https://github.com/sinfrogmedia/seamcutter/blob/main/docs/GUIDE.md#glue-pegs-or-recess),
[recipes](https://github.com/sinfrogmedia/seamcutter/blob/main/docs/GUIDE.md#recipes) and
[what to do when something goes wrong](https://github.com/sinfrogmedia/seamcutter/blob/main/docs/GUIDE.md#when-something-goes-wrong).

It is young: the pieces are checked by tests and in OrcaSlicer, but fits haven't been
tried on many printers. Print a small test first.

## Building it

Install [Rust](https://rustup.rs) with the `stable-x86_64-pc-windows-gnu`
toolchain, which needs no Visual Studio. Then:

    cargo build --release
    cargo test
    cargo run --release --example samples -- samples

`src/cut.rs` cuts and adds joints, `src/line.rs` works out drawn lines,
`src/around.rs` slices around the model, `src/find.rs` finds the line for a
clicked part, brush strokes or sorted colors, `src/paint.rs` handles colors,
`src/check.rs` and `src/orient.rs` look at how pieces print, `src/coupon.rs` makes the fit test,
`src/project.rs` keeps projects, `src/mesh.rs` repairs models, `src/files.rs` reads
and writes files, `src/glb.rs` reads GLB files, `src/skin.rs` turns their pictures
into filaments, and `src/shot.rs` draws the pictures of projects.
`src/app.rs` is the window, with its tools in `src/app/`, and `src/view.rs` draws
in 3D. `src/slicer.rs` opens the slicer, `src/update.rs` finds and installs
new versions, and `src/setup.rs` is the installer.

The keys in the guide and on the cheat sheet come from `src/app/help.rs`: run
`node tools/keys.js` after changing them.

`tools/package.ps1 -Staging` builds `SeamCutter Staging.exe`, a copy for trying
things out beside the released one.

If a build fails with "cannot find the path specified", the folder path is too
long for Windows. Set `CARGO_TARGET_DIR` to a short folder such as `C:\build`.

### Publishing a version

1. Raise `version` in `Cargo.toml`, run `cargo build` and commit both that and
   `Cargo.lock`.
2. Write what is new in `docs/releases/v1.0.0.md`, with the new number.
3. Push a tag with the same number: `git tag v1.0.0`, then `git push origin v1.0.0`.

GitHub then tests it, builds it and publishes the release, and installed copies
offer the update. `tools/package.ps1` makes the same files on your own computer
(it needs [Node.js](https://nodejs.org)). If you fork this, change `repository` in
`Cargo.toml`, as updates come from there.

## License

[MIT](LICENSE). The licenses of the packages it is built with are in
`THIRD-PARTY-LICENSES.txt` in the download. `vendor/windows-link` is Microsoft's,
under MIT or Apache 2.0, with a small change.

Bug reports and pull requests are welcome. For a cut that goes wrong, please
attach a model that shows it, if you may share it.
