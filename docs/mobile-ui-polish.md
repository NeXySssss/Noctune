# Mobile UI pass

Base: `phoneport` at `a9b5739`. This patch is independent of the earlier
playlist editor patch for the older `ym-*` checkout.

## What to check on a phone

| Area | Acceptance check |
| --- | --- |
| Navigation | Five labeled destinations; only the current tab has a tonal indicator. Search opens without raising the keyboard until the field is tapped. The fullscreen player's Queue returns to the player using either Back button. |
| Lists | Try a narrow portrait screen, a wide phone, and landscape. Long titles keep their artwork and action buttons. The current item stays aligned with all other rows. A failed/missing cover has a fallback. |
| Tracking touches | A tap on artwork or text opens the item; the heart and more button do not. Long scrolling or a cancelled drag cannot start playback or mutate the queue. A horizontal swipe or a long press on a track opens the same menu as **More**. |
| Empty/loading/error | Check blank search, loading, no results in the chosen category, failed search, and empty Favorites/Downloads/History. They should describe the next step, not all say “empty”. |
| Settings pickers | In Settings, tap accent, background, crossfade, lyrics offset, or cover budget. The current option is marked, choosing applies once, and Cancel/system Back/scrim leave the old value intact. The list scrolls separately from Settings on a short screen. |
| DJ pickers | In Queue, select transition style, timing, and duration directly. Close or back out without changing the mix. |
| Library picker | Open the More menu for a playlist. “Без папки”, existing folders, and “Новая папка…” appear without leaving the current tab. Selecting a folder moves only the playlist's local organization. Cancelling leaves it where it was. |
| Cover cache | “Очистить обложки” asks once in a sheet. Cancel does nothing. Confirm removes cover cache without removing downloaded tracks. |
| Accessibility | Verify navigation labels and player icon actions with TalkBack, and at least 48 dp for the expanded controls. Check the choice rows and Cancel using TalkBack, a keyboard, and a short viewport. |

[Material 3](https://m3.material.io/components/lists/guidelines) informs the shape, color hierarchy, and touch targets. [Apple HIG](https://developer.apple.com/design/human-interface-guidelines/pickers)
informs explicit choices, predictable dismissal, and non-destructive gestures.
This is the shared Android/Makepad UI layer, not a claim that the iOS build or
every feature in the desktop app has shipped.
