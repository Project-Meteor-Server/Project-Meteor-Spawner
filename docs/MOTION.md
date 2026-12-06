# Motion Guide

How things move in Meteor Spawner. It applies to every change that adds or changes something on screen.

## The rule

Motion shows what changed. Every change of state the person can see is animated, and nothing else moves.

- **Animate changes of state:** hover, press, selection, a tool or layer turning on, a page, dialog or card
  appearing, the camera jumping to a region.
- **Never animate for decoration.** Nothing moves unless the person or the app just did something.
- **Never make the person wait.** A click acts at once. The animation shows the result; it does not delay it.
  Anything the person drags or types follows the pointer or the keys with no easing.

## Values

All timings and the curve live in `theme::motion`. Use them; don't write a raw duration or curve anywhere else.

| Name    | Time   | Use for                                                             |
| ------- | ------ | ------------------------------------------------------------------- |
| `FAST`  | 120 ms | Hover and press                                                     |
| `STATE` | 180 ms | Selection, toggles, things appearing or going                       |
| `MOVE`  | 400 ms | The camera flying to a region                                       |

- **One curve:** `motion::ease`, Hairline's `cubic-bezier(0.2, 0.7, 0.2, 1)`. Quick start, soft landing.
- **Distance:** things that appear fade in and rise `motion::RISE` (6 px). Nothing slides across the window.
  The class picker leaves by fading where it is.
- **What changes:** opacity, color, a few pixels of position. Don't animate layout: a panel's size, a row's
  height, text reflowing.

Use the helpers instead of timing things by hand:

- `motion::toggle(ctx, id, on, secs)`: 0 to 1 as something turns on, back to 0 as it turns off.
- `motion::slide(ctx, id, target, secs)`: a number that follows its target.
- `motion::appear(ctx, id, key, secs)`: 0 to 1 again each time `key` changes.
- `theme::mix(a, b, t)`: a color between two theme colors.

## Limits

- **Every animation ends.** The only loop is the spinner, and only while something is loading. An idle window
  still uses no CPU: ask for a repaint only while something is moving. The helpers do this for you.
- **A new change wins.** If the target changes mid-animation, start from where it is now. Input cancels a camera
  flight.
- **Reduce motion.** The switch in Settings sets every duration to zero. Read durations through the helpers
  (or `motion::time`) so new work respects it without extra code. The loading spinner stays.
- **Animation state is bounded.** Give animated list rows a key from their data, not their position, and don't
  key animations by something that grows without limit.
- **The 3D scene is not rebuilt per frame for an animation.** Region fills, outlines and dots switch at once;
  the camera is what moves.
