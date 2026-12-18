# Mobile queue redesign

## Scope

Starts from the public `phoneport` commit `8856a6c`, which already contains the
prior UI patch. The queue opens on the current track and upcoming tracks, not
on the mixer. The current row opens the player and has its own separate
play/pause target. The **Сведение** button opens a settings screen; there is
one full-width row per setting. The overflow keeps previously played tracks,
playlist saving, recommendations, and destructive queue changes out of the
list's way. Back from the mixer restores the queue and its original navigation
context. The utility screens no longer render the Home snow/lights overlay.

The clear confirmation is a snapshot: if the active item or queue revision
changes, the confirmation is rejected instead of clearing a different set of
tracks. The host can still control Jam; guests see the queue but cannot edit it.

Shared app bars on Queue, Search, Library and Settings now use the same title
size and predictably placed navigation, instead of each screen defining a
different title and back pill.

The hierarchy follows [Material 3 top app bars](https://m3.material.io/components/top-app-bar/overview)
and the menu/confirmation approach follows
[Apple HIG context menus](https://developer.apple.com/design/human-interface-guidelines/context-menus).
This is a Makepad implementation, not Android Compose or native iOS UI.

## Verify

- At 320 and 360 logical pixels, the queue header, player row, and first
  upcoming tracks stay visible without fitting DJ settings into a button grid.
- Enter the queue from the fullscreen player, open **Сведение**, then return
  twice: the first Back returns to the queue and the second returns to the
  player. Previous items can still be opened from the overflow.
- Open the clear confirmation and cancel. Then reopen it, change tracks or
  the queue from another surface, and confirm: the stale action must not
  remove anything. During My Wave, the confirmation explains that it also
  stops the station after the current track.
- In Jam guest mode, no transport, DJ controls or editable queue actions
  should be offered.
- Check keyboard focus, large system text and touch on a physical Android
  device before release.
