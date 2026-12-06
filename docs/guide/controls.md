# Controls

Every key and mouse action. The bar at the bottom of the window shows the ones that apply right now.

## Camera

| Do this              | To                         |
| -------------------- | -------------------------- |
| Right-drag           | Look                       |
| `W` `A` `S` `D`      | Move                       |
| `Q` / `E`            | Go down / up               |
| Hold `Shift`         | Move faster                |
| Mouse wheel          | Change the fly speed       |
| `F`                  | Fly to the selected region |

Double-click a region in the list to select it and fly to it.

## Tools

| Key   | Does                                                                                         |
| ----- | -------------------------------------------------------------------------------------------- |
| `R`   | Starts drawing a region. With no class picked yet, the class picker opens first. Pressed while drawing, it goes back to selecting. |
| `C`   | Opens the class picker: for the selected region's class, or for the class you draw with      |
| `/`   | Puts the cursor in the region list's filter                                                  |
| `Esc` | Deselects the region. In the filter, clears it                                                |

## Selecting and editing

| Do this                    | To                                                              |
| -------------------------- | --------------------------------------------------------------- |
| Click a region             | Select it                                                       |
| Drag a corner              | Move the corner                                                 |
| `Shift`-drag inside        | Move the whole region                                           |
| Click an edge dot          | Add a corner there; keep the button down to drag it into place  |
| Double-click an edge       | Add a corner                                                    |
| `Alt`-click a corner       | Remove the corner                                               |

## Drawing

| Do this                              | To                                                    |
| ------------------------------------ | ----------------------------------------------------- |
| Click                                | Add a point                                           |
| `Enter`, or click the first point    | Close the region                                      |
| `Backspace`                          | Take back the last point                              |
| `C`                                  | Pick another class and keep the points                |
| `Esc`                                | Clear the points. With none placed, stop drawing      |

## Class picker

| Do this                    | To                                         |
| -------------------------- | ------------------------------------------ |
| Type                       | Search by name, id, model or genus         |
| `Up` / `Down`              | Move through the list                      |
| `Enter`, or double-click   | Pick                                       |
| `Tab`                      | Go between the search and the filters      |
| `Esc`                      | Cancel                                     |

## Numbers in the right panel

| Do this              | To                                                                              |
| -------------------- | ------------------------------------------------------------------------------- |
| Drag sideways        | Change the number                                                               |
| `Shift`-drag         | Change it in finer steps                                                        |
| `Ctrl`-drag          | Change it by 5                                                                  |
| Click                | Type a number: `Enter` keeps it, `Esc` puts the old value back, `Up` and `Down` step it |

## Save and undo

| Keys                              | To                          |
| --------------------------------- | --------------------------- |
| `Ctrl+S` (`Cmd+S` on macOS)       | Save the zone's region file |
| `Ctrl+Z` (`Cmd+Z` on macOS)       | Undo, up to 100 steps       |

The app asks before it throws away changes you have not saved.

Next: [Finding regions](finding-regions.md).
