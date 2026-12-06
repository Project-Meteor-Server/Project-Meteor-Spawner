# Editing regions

## In the 3D view

| Do this                    | To                                                              |
| -------------------------- | --------------------------------------------------------------- |
| Click a region             | Select it                                                       |
| Drag a corner              | Move the corner                                                 |
| `Shift`-drag inside        | Move the whole region                                           |
| Click an edge dot          | Add a corner there; keep the button down to drag it into place  |
| Double-click an edge       | Add a corner                                                    |
| `Alt`-click a corner       | Remove the corner                                               |

The selected region shows its corners, and a dot in the middle of every edge long enough to carry one. The
corner under the pointer names itself: which corner it is and where it stands. A bar at the bottom of the view
holds how many monsters the region keeps up, their levels, **Frame** and **Delete**.

The **Under cursor** card in the view's top right corner says what the pointer is on, with either tool: the
place, what the navmesh has there (walkable ground, water, ground monsters keep off, or nothing), the region and
its corner, and the nearest legacy spawn point.

<p align="center">
  <img src="../images/edit-region.webp" alt="A selected region in the 3D view: its corners and edge dots, the corner under the pointer naming itself, the bar at the bottom and the Under cursor card" width="640">
</p>

## In the panel on the right

The panel says what the selected region does in a sentence, then holds its name, class, how many monsters it
keeps up, their levels, how long they take to come back, and its notorious monster lottery. A problem the
server would trip on shows in red under the field that causes it.

Drag a number in that panel sideways to change it. `Shift` makes the drag finer and `Ctrl` goes by 5. Click a
number to type one: `Enter` keeps it, `Esc` puts the old value back, and `Up` and `Down` step it.

Click the region's class, or press `C`, to [pick another actor class](drawing-regions.md#pick-an-actor-class).
**Add NM** in the lottery adds a notorious monster the same way.

## With no region selected

The panel sums up the zone: its regions, the monsters up at once, the NM lotteries, the problems, and the
legacy classes that have no region yet. **Draw** next to one picks that class and starts drawing.

Next: [Region files](region-files.md).
