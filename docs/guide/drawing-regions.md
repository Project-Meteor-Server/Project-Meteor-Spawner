# Drawing regions

## Draw a region

1. Press `R`, or click the draw tool. With no class picked yet, the class picker opens: pick the monster the
   region is for, and drawing starts.
2. Click points on the ground to outline the region.
3. Press `Enter`, or click the first point, to close it.

`Backspace` removes the last point. `Esc` cancels. `C` picks another class and keeps the points.

The new region starts at the levels that class's legacy spawn points have in the zone, or at 1 to 1 when it
has none there.

With no region selected, the panel on the right lists the legacy classes that have no region yet. **Draw**
next to one picks that class and starts drawing.

## Pick an actor class

The class picker lists the actor classes with their id, model, genus and pools, and how many legacy spawn
points and regions each has in the open zone. What a pick does depends on how you opened it:

| Do this                                          | To                                                  |
| ------------------------------------------------ | --------------------------------------------------- |
| `R` with no class picked                         | Pick the class and start drawing                    |
| `C` with no region selected, or while drawing    | Pick another class and draw with it                 |
| `C` on a region, or click its class on the right | Change its class: it takes the class's name and first pool, and keeps its levels |
| **Add NM** in a region's lottery                 | Add that notorious monster to the lottery           |

Type to search by name, id, model or genus. **Show** narrows the list to the classes in this zone, the ones
you picked last, the ones in pools or the notorious monsters, and **Genus** to one kind of monster. `Up` and
`Down` move through the list, `Enter` or a double-click picks, `Tab` goes between the search and the filters,
and `Esc` cancels.

<p align="center">
  <img src="../images/class-picker.webp" alt="The class picker: the filters on the left, the actor classes with their legacy spawn points and regions in the zone, and what the pick will do at the bottom" width="100%">
</p>

Next: [Editing regions](editing-regions.md).
