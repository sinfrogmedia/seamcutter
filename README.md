# SeamCutter

Cuts STL and 3MF models into printable pieces along seams you control. A free
Windows app, written in Rust.

![A plain model gets painted, then comes apart into 7 parts by color](docs/demo.gif)

*Painting is sped up, and waiting is trimmed.*

- Paint a model in **Seam Painter**: a click fills up to the edges of the shape, and
  a brush does the details
- **Flat** seams at any angle, **drawn** seams, and seams **around** the model,
  such as along the border between two colors
- Click an arm to take it off, brush over what should come off, or say which
  colors go to which piece, and it finds the seam. It can do the other arm, too
- **Plug-in** pieces for eyes and badges, and **keys** you place by hand
- Pegs, dowels, recesses, or plain faces to glue
- Keeps painted colors, and can split a model by color
- Lets you change an earlier cut, and does the later ones again
- Checks whether the pieces will print, and turns them to need less support
- Exports closed solids as one 3MF or separate STLs

It is young: the pieces are checked by tests and in OrcaSlicer, but fits haven't
been tried on many printers. Print a small test first.

## Installing

Download `SeamCutter-windows.zip` from the
[latest release](https://github.com/sinfrogmedia/seamcutter/releases/latest),
unpack it and run `SeamCutter.exe`. It needs Windows 10 or 11, 64-bit. The program
isn't signed, so Windows may warn about it the first time.

### Updates

At the start SeamCutter asks GitHub whether there is a newer version. If so, an
**Update** button appears at the top right; nothing is downloaded until you
press it, and it takes effect the next time you open the program. Click the
version number there to check by hand or to turn this off. Nothing about you or
your models is sent.

## Using it

1. Run `SeamCutter.exe`, then open a model or drop one onto the window.
2. Pick a tool at the left and set up the seam, on the model or in the card at
   the right.
3. Press **Slice into 2**. Pick any piece at the bottom and go on, as often as
   needed. **Pull apart** spreads the pieces to look between them.
4. Press **Export** to check the pieces and save them.

Drag to turn, Shift-drag to move, scroll to zoom.

| Keys | |
| --- | --- |
| Ctrl+O, Ctrl+S, Ctrl+E | Open, save the project, export |
| Ctrl+Z, Ctrl+Y | Undo, redo |

STL files don't store units, so they are read as millimeters.

### Changing an earlier cut

The list next to Undo holds every step. **Change** brings a step back with its
settings. Adjust it, press **Do it again like this**, and the later steps are
done again on the new pieces. The cross takes a step out. If a later step no
longer works, SeamCutter says so and leaves it out.

**Save project** keeps the pieces, the steps and the settings in a `.seamcut`
file, to go on another day.

## Seam Painter

![Brushing the trim of a robe](docs/painter.png)

Switch between **Seam Painter** and **Seam Cutter** at the top. Paint first, then
cut: the colors stay on every piece and go along into your slicing program.

- **Brush** (B) paints by hand. The ring shows its size on the model: hold Ctrl and
  scroll to change it. It stops at creases unless you switch that off.
- **Fill** (F) paints everything up to the edges of the shape, like a whole boot
  or belt. It lights up before you click: hold Ctrl and scroll to grow or shrink it,
  or set the **Spread**. Drag to fill several areas.
- **Outline** (O) fills what you draw around. Click points around an area, or draw
  around it, and click the first point again to fill it. The line clings to creases
  unless you switch that off. Backspace takes back the last point, and right-drag
  turns the model in between, so you can go all the way around something.
- **Eraser** (E) takes off what you painted and brings back what was there before.
  It only takes off the color you touch first, so the ones beside it are safe.
- **Smooth** (S) evens out a jagged edge between two colors. Go along it with the
  brush, more than once if you like. Smoother edges also make smoother seams.
- **Pick** (P) takes a color from the model.
- **Merge colors** shows how much of the model each color covers and turns one color
  into another. Point at a color to see how that would look. When you save a 3MF
  afterwards, the colors left are numbered from 1 on, so your slicer only asks for
  as many filaments as there are. Switch that off in Export to keep the numbers.
- **Protect this color** (L) keeps a color as it is: nothing paints over it, erases
  it or smooths it away. Right-click any color to protect it too.
- **Paint both sides** does the other arm or leg too, for models that are the
  same on both sides. It is off to begin with.
- **Clean up** takes specks away and smooths borders.

The keys 1 to 9 choose a color, and [ and ] change the size or the spread. Scroll
to zoom in on what is under the pointer. Each color is a filament number, so load
filaments in your slicing program in the same order.

## Tools

### Flat

![A figure with a flat seam through its middle](docs/flat.png)

Drag the orange arrow to move the seam and the two round handles to tilt it, or
type exact numbers. Double-click the model to put the seam there. **See the face
of the seam** shows where pegs go: click to add one, drag to move it, right-click
to remove it. Red ones may break through the surface.

### Draw

The cut goes straight through the model from where you are looking, so pick a
view or right-drag to turn the model first. Drag across it to draw freely, or
click points and double-click (or press Enter) to finish. End where you started
to cut out a shape. Then drag a point to move it, click the line to add one, and
right-click a point to remove it.

The line's ends run on past the model, so it always cuts through. If the line
hooks back on itself like a jigsaw piece, the parts slide together and lock, so
they get no pegs. **Face gap** is the space between the two faces.

### Around

![The border between head and body, found by its colors](docs/around.png)

Cuts along a line that goes all the way round, instead of straight through.

- **Part**: click an arm, a head or anything else that sticks out. The line goes
  where it is narrowest. *Place* steps through other narrow places, and *Move*
  slides the line along the part.
- **Brush**: paint roughly over what should come off. A few strokes take the
  whole part; turn off *Take the whole part* to follow the edge of the paint.
  Drag with the right button to turn the model.
- **Colors**: say which colors go to piece 1 and which to piece 2, and leave those
  that are on both on *Either*. Where the two touch in several places, like a skirt
  that is stuck to the legs, all of them are cut at once, exactly along the paint.
  Or click a colored area on the model, such as a bare arm: it comes off by itself,
  in only that color. With **Recess**, one of the two gets a thick body with straight
  sides and a flat back, *Depth* deep in the other, so that it prints and fits easily.

  ![A chest with a solid body, lifted out of the robe it plugs into](docs/apart.png)

- **Border** marks the edges between colors that the model can come apart along,
  such as the edge of a belt. Click one. If there is only one, it is already
  chosen. Edges around a hollow, such as a neckline, are left out.
- **Stroke**: drag once across an arm, leg or neck, and the line goes around it.
- **Points**: click points around the model, turning it as you go. Click the
  first one again, or press Enter, to close the line.

Points can be dragged, added and removed afterwards. **Adjust by hand** turns a
color's edge into such points. You get two objects, each with its own colors.

*Slice the other side, too* makes the same cut and joint on the other arm or leg.
A pale line shows where. It is also there for flat seams and plug-in pieces.

### Plug-in

Takes out an eye, a badge or a hat as a piece that plugs back in, for printing it
in another color. Choose a color, drag a **Circle** outward from its middle, or
click points around it. The piece gets a tapered body and the model gets the
hole for it. Drag the arrow to set how deep it goes.

### Key

Places keys on the seam by hand. The model opens at the seam: click the face to
add a key, drag it to move it, and drag its arrow to change its depth. Keys can
be boxes, round or six-sided, and loose, with a socket on both sides. Red ones
don't fit.

### Colors

Takes the ticked colors off as an object of their own, without a seam. They
touch the rest without a gap, so parts that wrap around each other can't be
taken apart after printing. **Make one piece of each color** splits the model by
filament.

## Models with several parts or colors

A 3MF with several parts, such as one color each, is cut as one object. Each
side's parts stay together in the export and keep their filament numbers. Choose
**Only this piece** to cut one part on its own.

**Keep parts or colors whole** hides a seam: cut the cloth behind a belt, and
keep the belt whole on one side. The other side is trimmed a little, so it slides
off without catching.

Paint from OrcaSlicer, Bambu Studio and PrusaSlicer is shown in the filament
colors saved in the 3MF, and stays on the pieces when they are exported as 3MF.
STL can't hold colors. Paint is only skin deep, so **Paint depth** sets how far
each color goes in when a model is split by color; thinner walls are shared
between the colors on their two sides. Painted specks smaller than 1 mm² take
the color around them.

## Joints

| Joint | What you get |
| --- | --- |
| Glue | Plain, matching faces |
| Pegs | Pegs on one side, holes in the other |
| Dowels | Holes in both sides and loose pins to print |
| Recess | A step in a shallow pocket with sloped walls (Around only) |
| Keys | Shapes you place and size yourself |

A recess lines the two sides up for gluing. **Slope** is how far its walls lean
in; at 45° and more they print without support.

**Fit gap** is the space left all round. What a printer needs differs, so
**Print a fit test** saves a small print of the joint with sockets for five gaps.
Use the smallest one that goes together.

## Will it print?

![Two halves on the plate, with what to look out for](docs/export.png)

**Export** shows the pieces on the plate and checks each one: whether it fits the
printer, how much of it needs support (in red), and whether it has holes, loose
bits, walls too thin to print, or very little to stand on. Objects are turned the
way that needs the least support. The round arrow next to one tries another way
up, or untick **Turn for the least support** to leave them as they were. These
are estimates; your slicer has the last word.

The colors go along: OrcaSlicer 2.5.5 and later shows each filament in the color
it has in SeamCutter, on top of your own presets. Older versions and other slicers
keep the same areas, but show them in their own filament colors.

**Open in OrcaSlicer** hands the pieces straight to your slicer. *Other…* picks
another one. Or save everything as one 3MF, or as a folder of STLs. Earlier STL exports are never
overwritten. A 3MF keeps names, colors and filament numbers. Infill, walls and
other print settings stored on the original's parts are left out, so the slicer's
own apply.

## Building it

Install [Rust](https://rustup.rs) with the `stable-x86_64-pc-windows-gnu`
toolchain, which needs no Visual Studio. Then:

    cargo build --release
    cargo test
    cargo run --release --example samples -- samples

`src/cut.rs` cuts and adds joints, `src/line.rs` works out drawn lines,
`src/around.rs` slices around the model, `src/find.rs` finds the line for a
clicked part, brush strokes or sorted colors, `src/paint.rs` handles colors,
`src/plug.rs` and `src/key.rs` make plug-in pieces and keys, `src/check.rs` and
`src/orient.rs` look at how pieces print, `src/coupon.rs` makes the fit test,
`src/project.rs` keeps projects, `src/mesh.rs` repairs models and `src/files.rs` reads and writes files.
`src/app.rs` is the window, with its tools in `src/app/`, and `src/view.rs` draws
in 3D. `src/slicer.rs` opens the slicer, and `src/update.rs` finds and installs
new versions.

`tools/package.ps1 -Staging` builds `SeamCutter Staging.exe`, a copy for trying
things out beside the released one.

If a build fails with "cannot find the path specified", the folder path is too
long for Windows. Set `CARGO_TARGET_DIR` to a short folder such as `C:\build`.

### Publishing a version

1. Raise `version` in `Cargo.toml`, run `cargo build` and commit both that and
   `Cargo.lock`.
2. Push a tag with the same number: `git tag v0.2.0`, then `git push origin v0.2.0`.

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
