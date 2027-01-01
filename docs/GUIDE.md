# How to use SeamCutter

SeamCutter does two things: **Seam Painter** gives a 3D model its colors, and
**Seam Cutter** slices it into pieces you can print. You can use either one alone.

Press **F1** in the program at any time to see all keys. There is also a
[cheat sheet to print](cheat-sheet.pdf).

1. [Your first model in 5 minutes](#your-first-model-in-5-minutes)
2. [Finding your way around](#finding-your-way-around)
3. [Seam Painter](#seam-painter-give-it-color)
4. [Seam Cutter](#seam-cutter-take-it-apart)
5. [Glue, pegs or recess?](#glue-pegs-or-recess)
6. [Exporting](#exporting)
7. [Projects and getting work back](#projects-and-getting-work-back)
8. [All shortcuts](#all-shortcuts)
9. [Recipes](#recipes)
10. [When something goes wrong](#when-something-goes-wrong)

## Your first model in 5 minutes

You start with a plain figure, and end with colored pieces ready for your slicing
program.

1. **Open it.** Drop an STL, 3MF or GLB file onto the window, or press **Open a file**.
2. **Paint the big areas.** Go to **Seam Painter** at the top, pick a color at the right
   and the **Fill** tool at the left. Point at the shirt: what lights up is what a click
   fills. Too much or too little? Hold Ctrl and scroll. Then click.
3. **Paint the details.** Take the **Brush** and paint by hand. Drag beside the model to
   turn it.
4. **Take a part off.** Press **Go to Seam Cutter**, then **Detach** and **Colors**. Click
   a shoe. Hold Ctrl and click its sole and the other shoe, too.
5. **Slice.** Choose **Glue**, then press the orange **Slice** button. The pieces come
   apart, and **Pull apart** at the bottom spreads them further.
6. **Export.** Press **Export** at the top right. See what it says about each piece, then
   press **Save as one 3MF**, or open the pieces straight in your slicing program.

![Clicking the shoes and the head of a figure, and slicing them off](detach.gif)

Nothing you do changes the file you opened, and Ctrl+Z takes back every step.

## Finding your way around

![The window, with numbers on its parts](window.png)

1. **File menu, undo, redo, steps, size and help.** A dot after the name means there is
   something you haven't saved. The list holds every cut so far (see
   [Changing an earlier cut](#changing-an-earlier-cut)).
2. **Projects, Seam Painter, Seam Cutter.** Switch between them whenever you like.
3. **Version, printer, Export.** Click the printer to enter the largest size it can make.
   Click the version to look for updates.
4. **Tools.**
5. **Settings** of the tool you picked, with the button that does it.
6. **The cube.** Drag it to turn the view. Click a side, an edge or a corner to look from
   there. The house shows the whole model again.
7. **The model.** Drag to turn it, Shift+drag to move it, scroll to zoom.
8. **Pieces.** Click one to work on it, double-click to rename it. The eye hides it. The
   three dots have more, such as **Show only this** and **Separate loose parts**, which
   splits a piece where its bodies don't touch.
9. **Pull apart** spreads the pieces so that you can look between them. The button above
   it switches between your filament colors and a color for each piece.

![Clicking the sides of the cube turns the model](cube.gif)

All movement goes by the spot under the pointer: the view turns around it and zooms to
it. The view never goes through the model.

While you paint or draw, the left button does the work. Turn with the **right button**, or
drag beside the model.

Longer jobs show how far they have got. **Cancel** stops one and leaves everything as it
was.

### Files you can open

| File | Good to know |
| --- | --- |
| STL | Has no colors and no units. It is read as millimeters. |
| 3MF | Keeps colors painted in OrcaSlicer, Bambu Studio or PrusaSlicer. |
| GLB | Has a picture wrapped around it, common for models made by AI. |
| `.seamcut` | A project you saved in SeamCutter. |

When you open a **GLB**, SeamCutter turns its picture into filament colors and shows the
result next to the original:

- **Colors** sets how many filaments to use.
- Click a spot on the original to use exactly that color. Click a color to change it, or
  its cross to leave it out.
- **Clean up specks and borders** takes away spots too small to print. Switch it off if
  small details, like eyes, get lost.
- **Height** sets the size, as these files come at any size.

Shadows in the picture may become a color of their own. Paint over them, or use **Merge
colors**. Compressed GLB files (Draco or meshopt) can't be read.

### Change the size

Click the double arrow at the top, next to the help. Type a new **Height**, **Width** or
**Depth**, in millimeters or inches, or set the **Scale** in percent.

- **Keep proportions** changes all sides alike. Switch it off to make the model only
  taller, or only wider.
- Your colors stay, and the model stays on the ground. Undo brings the old size back.
- Pieces you have sliced change together, so they still fit each other. The space in
  their joints changes too, though: at half the size, a gap of 0.15 mm is only 0.08 mm.
  So set the size **before** you slice, if you can.

The program remembers whether you use millimeters or inches, and shows the sizes of the
pieces that way. The settings of the tools are always in millimeters.

## Seam Painter: give it color

![Seam Painter with its tools at the left and the colors at the right](painter-window.png)

Paint first, then cut: the colors stay on every piece and go along into your slicing
program.

| Tool | Key | Best for |
| --- | --- | --- |
| Fill | F | Whole areas: a shirt, a boot, a belt |
| Brush | B | Details, stripes, and what Fill doesn't catch |
| Outline | O | An area with a clear edge that Fill runs over |
| Eraser | E | Taking your paint off again |
| Smooth | S | Jagged edges between two colors |
| Pick | P | Going on with a color that is on the model |

### Fill

![Clicks fill the shirt, the pants and the arm of a figure](painter.gif)

Fills everything up to the edges of the shape. It lights up before you click. Hold Ctrl
and scroll to grow or shrink it, or set **Spread**. Drag to fill several areas.

**Stop at other colors** only fills the color you click, and leaves what you painted
around it alone.

### Brush

![Painting stripes on a shirt](brush.gif)

The ring shows its size on the model. Hold Ctrl and scroll to change it, down to 0.1 mm.
**Stop at creases** keeps the paint on this side of a crease, so you don't have to be
neat. Switch it off to paint freely.

### Outline

![Drawing around a patch on a leg fills it](outline.gif)

Click points around an area, or draw around it. Click the first point again, or press
Enter, and what is inside gets the color. **Fill the other side** swaps inside and
outside. The line clings to creases unless you switch off **Follow creases**. You can
turn the model with the right button in between, so you can go all the way around something.

### Eraser, Smooth and Pick

- **Eraser** brings back what was there before you painted. It only takes off the color
  you touch first, so the ones beside it are safe.
- **Smooth**: go along the edge between two colors, more than once if you like. Smoother
  edges also make smoother seams.
- **Pick**: click a color on the model to go on painting with it.

### Colors

- **Add** one with the plus, and click the large square below to change it.
- **Protect this color** keeps it as it is: nothing paints over it, erases it or smooths
  it away. Right-click any color to protect it.
- **Merge colors** shows how much of the model each color covers, and turns one into
  another. Point at a color to see how that would look.
- **Drag a color** to change the order. Each color is a filament number, so put them in
  the order your filaments are loaded in. The paint on the model stays the same.

### Also handy

- **Paint both sides** does the other arm or leg at the same time, for models that are
  the same on both sides.
- **Clean up** takes specks away and smooths borders everywhere.
- **Fill everything** gives the whole model one color.

## Seam Cutter: take it apart

| What you want | Use |
| --- | --- |
| Split a large model straight through | **Flat** |
| A cut that follows a shape, such as above a belt | **Draw** |
| Take off a head, arm, foot, hair or anything painted | **Detach** |

You can go on slicing as often as needed. With more than one piece, **Everything** slices
all visible pieces the seam crosses, and **Only this piece** just the one you picked at
the bottom.

### Flat

![Pulling the seam down to the waist and slicing](flat.gif)

Drag the orange arrow to move the seam, and the two round handles to tilt it, or type
exact numbers. Double-click the model to put the seam there.

**See the face of the seam** shows where the pegs go. Click to add one, drag to move it,
right-click to take it out. Red ones may break through the surface.

### Draw

![Drawing a wavy line across a shirt and slicing along it](draw.gif)

The cut goes straight through the model from where you are looking, so turn the model
first. Then drag across it, or click points and double-click to finish. End where you
started to cut out a shape.

Afterwards, drag a point to move it, click the line to add one, and right-click a point
to take it out. **Face gap** is the space between the two faces.

If the line hooks back on itself like a jigsaw piece, the parts slide together and lock,
so they get no pegs.

### Detach

![The head of a figure is picked, with a green line around its neck](around.png)

Cuts along a line that goes all the way around, instead of straight through. A green line
shows where it comes apart. There are several ways to say what should come off:

| Way | What you do | Best for |
| --- | --- | --- |
| **Part** | Click an arm, a head or anything that sticks out | Models without paint |
| **Colors** | Click a colored area, Ctrl+click more of them | Painted models |
| **Brush** | Paint roughly over what should come off | Odd shapes |
| **Border** | Click an edge between two colors | Belts, bands, collars |
| **Stroke** | Drag once across an arm, leg or neck | A quick line around a limb |
| **Points** | Click points around the model, turning it as you go | Full control |

**Part** puts the line where it is narrowest. *Place* steps through other narrow places,
and *Move* slides the line along.

**Colors** takes off exactly what you painted. Areas that touch come off as one piece, and
areas that don't, like two shoes, as a piece each. The list shows every part with its
size: point at one to find it on the model, or press the cross to leave it on.

*Whole colors instead* works without clicking areas:

- **Along a seam**: say which colors go to piece 1 and which to piece 2. Leave those on
  both on *Either*. Where the two touch in several places, all of them are cut at once.
- **Every spot**: takes off all spots of the ticked colors as one object. Parts that wrap
  around each other can't be taken apart after printing.
- **Make one piece of each color** splits the model by filament.

**Adjust by hand** turns the line into points that you can drag.

### Models with several parts

A 3MF with several parts is cut as one object. Each side's parts stay together and keep
their filament numbers.

**Keep parts or colors whole** hides a seam: cut the cloth behind a belt, and keep the
belt whole on one side.

Paint is only skin deep. When a model is split by color, **Paint depth** sets how far each
color goes in.

### Changing an earlier cut

The list next to Undo holds every step. **Change** brings one back with its settings.
Adjust it, press **Do it again like this**, and the later steps are done again on the new
pieces. The cross takes a step out. If a later step no longer works, SeamCutter says so
and leaves it out.

## Glue, pegs or recess?

![Glue, Pegs and Recess](joints.png)

| Joint | What you get | Pick it when |
| --- | --- | --- |
| **Glue** | Plain faces that match exactly | You want it simple, or the part is thin |
| **Pegs** | Pegs on one side, holes in the other | The part is thick enough, and should line up by itself |
| **Dowels** | Holes in both sides, and loose pins | Both sides should print flat (Flat and Draw only) |
| **Recess** | A step that sits in a pocket | You glue it, and want it to line up (Detach only) |

Not sure? Take **Glue**. It always fits.

With Detach, pegs and recesses show inside the model before you slice. The panel tells
you if there isn't enough room for them.

**Fit gap** is the space left all around the joint. It starts at 0.15 mm, but every
printer differs. **Print a fit test** saves a small print with five sockets, marked with
1 to 5 dots for gaps of 0.05, 0.1, 0.15, 0.2 and 0.3 mm. Use the smallest one that goes
together.

When you detach by **Colors** with a **Recess**, what you clicked gets a body with a flat
end to print it on, such as a neck below a head. It slides straight in. *Taper* makes it narrower on its way in,
so that it finds its place. With the other ways, *Slope* sets how far the walls lean in:
at 45° and more they print without support.

## Exporting

![Five pieces on the plate, with what to look out for](export.png)

**Export** (Ctrl+E) lays the pieces on the plate and checks each one.

| It says | What to do |
| --- | --- |
| Too big for the printer | Slice it again, or check the printer size at the top |
| Fits only when it is turned | Turn it in your slicing program |
| Needs support under … cm² | Nothing, or press the round arrow to try another way up. Red shows where |
| Stands on very little | Print it with a brim |
| Has walls thinner than 0.8 mm | Fine edges may not print. Look at it in the slicing program, or make the model larger there |
| Has holes in its surface | Repair the original model, or see what the slicing program makes of it |
| Has loose bits too small to print | Usually harmless |

A warning doesn't stop you from exporting. These are estimates, and your slicing program
has the last word.

- **Turn for the least support** lays every piece on its best side.
- **Keep the assembled position** leaves every piece where it was in the model.
- **Save as one 3MF** keeps names, colors and filament numbers. Take this one if there is
  paint.
- **Separate STL files** makes a folder with a file for each piece, without colors.
- **Open in OrcaSlicer** (or the slicing program you have) hands the pieces over directly.
  *Other…* picks another program.

OrcaSlicer 2.5.5 and later shows each filament in the color it has in SeamCutter. Other
programs keep the same areas, but show them in their own filament colors, so load
filaments in the same order. Infill, walls and other print settings from the original
file are left out, so your slicing program's own apply.

## Projects and getting work back

**Save project** (Ctrl+S) keeps the model, its paint, the pieces and every step in one
`.seamcut` file, so that you can go on another day.

**Projects** at the top shows your saved projects with a picture of each. If you used the
installer, new ones go to the `Projects` folder where the program is installed, unless
you pick another place. Add more folders to look in under **Folders**.

Unsaved work is **autosaved every 5 minutes**, also while you paint. That goes to a place
of its own and never changes your files. If the program closes before you saved, it offers
to bring your work back the next time you open it.

## All shortcuts

<!-- keys -->

### Anywhere

| Press or do | What happens |
| --- | --- |
| F1 or ? | Show this list |
| Ctrl+O | Open a model or project |
| Ctrl+S | Save the project |
| Ctrl+Shift+S | Save it under another name |
| Ctrl+E | Check and export the pieces |
| Ctrl+Z | Undo |
| Ctrl+Y or Ctrl+Shift+Z | Redo |

### Looking around

| Press or do | What happens |
| --- | --- |
| Drag | Turn the view |
| Right-drag | Turn it while you paint or draw |
| Middle-drag or Shift+drag | Move the view |
| Scroll | Zoom to the pointer |
| Home | Show the whole model |
| Click the cube | Look from that side |
| Drag the cube | Turn the view |

### Seam Painter

| Press or do | What happens |
| --- | --- |
| B | Brush |
| F | Fill |
| O | Outline |
| E | Eraser |
| S | Smooth |
| P | Pick a color from the model |
| 1 to 9 | Choose a color |
| [ and ] | Smaller or larger brush or fill |
| Ctrl+scroll | The same, over the model |
| L | Protect the chosen color |
| Right-click a color | Protect that color |
| Drag a color | Change the order |
| Enter | Close the outline and fill it |
| Backspace | Take back its last point |
| Esc | Start the outline over |

### Seam Cutter

| Press or do | What happens |
| --- | --- |
| Double-click the model | Flat: put the seam there |
| Ctrl+click | Colors: add or leave out an area |
| Enter | Draw and Points: finish the line |
| Double-click | Draw: finish the line |
| Esc | Draw: start over |
| Drag a point | Move it |
| Click the line | Add a point |
| Right-click a point | Take it out |
| Shift, dragging an arrow | Change a size in finer steps |
| Double-click a piece | Rename it |

<!-- /keys -->

On the Export page, undo and redo only change what was set there.

## Recipes

### Take the shoes off

1. In Seam Painter, fill the shoes with a color of their own.
2. In Seam Cutter, choose **Detach**, then **Colors**.
3. Click one shoe. Ctrl+click its sole and laces if they have other colors, then the
   other shoe.
4. Choose **Glue** and slice. Each shoe becomes a piece.

### Separate the hair

1. In Seam Painter, fill the hair. Paint over what Fill missed with the Brush.
2. Go along the hairline with **Smooth**. The seam follows the paint, so a clean edge
   makes a clean seam.
3. Choose **Detach**, **Colors**, and click the hair.
4. Choose **Glue**, as hair is often too thin for a joint, and slice.

### Paint stripes on a shirt

1. Fill the shirt with the main color.
2. Protect the colors beside it, such as the skin: right-click them.
3. Take the **Brush** and the stripe color. Set the size with Ctrl+scroll.
4. Paint the stripes, and turn the model with the right button to go on around it.
5. Go along rough edges with **Smooth**.

### Split a model that is too big for the printer

1. Click the printer size at the top right and enter yours.
2. Choose **Flat**, and double-click the model where the seam should be. The waist or
   below a belt hides it well.
3. Choose **Pegs** and slice.
4. The list at the bottom says which pieces fit. Pick one that doesn't, and slice again.

### Detach a head from a plain model

1. Choose **Detach**, then **Part**, and click the head.
2. Pull **Move** until the green line is where you want it.
3. Pick a joint. If the panel says there is no room, take thinner pegs or **Glue**.
4. Slice, and double-click the piece at the bottom to name it.

## When something goes wrong

**Windows warns me about the program.** It isn't signed, so Windows doesn't know it yet.
If you downloaded it from the
[SeamCutter releases page](https://github.com/sinfrogmedia/seamcutter/releases/latest),
choose **More info**, then **Run anyway**.

**"No flat end fits" or "There is no room".** The part is too thin there for that joint.
Try less depth, thinner pegs, or **Glue**. In the list of parts, **Use glue** changes only
the one that has no room.

**"Has walls thinner than 0.8 mm".** Twice the width of a common 0.4 mm nozzle. Often it
is just a thin edge, such as the brim of a hat or the ends of hair, and still prints well enough.

**The slice doesn't work.** Move the seam a little, or draw it more simply. Models with
holes in their surface or parts that cross each other are the hardest.

**Fill takes too much or too little.** Hold Ctrl and scroll while you point at the model.
If it still runs over, switch on **Stop at other colors**, or use **Outline**.

**The eraser does nothing.** It only takes off what you painted in this program. Colors
that came with the file stay. Paint over them instead.

**It is slow.** Models with millions of triangles take longer. Hide pieces you don't need
with the eye, and close other large programs.

**My colors are wrong in the slicing program.** Load the filaments in the order they have
in SeamCutter, and export as 3MF, as STL can't hold colors.

**Something else?** Write to us in the
[issues](https://github.com/sinfrogmedia/seamcutter/issues). Please attach a model that
shows it, if you may share it.
