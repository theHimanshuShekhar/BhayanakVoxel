# Menus

Agreed on 2027-01-01. [`spec.md`](spec.md) (M1a, Saves) says what the start menu and opening a World do. This file says how the menus look and move, and what is in the pictures.

The menus are the screens around play: the intro, Home, Settings and pause, New World, Worlds, and opening a World. The clickable mock-up is <https://2szfrsp6dfgb.postplan.dev> (use the **Meadow** type style). It shows look and movement. It does not show how the game is built.

As in `CONTEXT.md`: on screen a Save is called a **World**. This text says Save for the thing on disk and "World" only for words on screen.

## Choices

| Screen | Choice |
|---|---|
| Intro | Zoom down from space to the player's last view |
| Home | A rail of choices on the left, saved pictures behind it |
| Settings | A drawer over the picture, with search. In play it is also the pause screen |
| New World | The Planet of the seed, turning beside the form |
| Worlds | A list, with the chosen Save's details beside it |
| Opening | The real place, live, sharpening from where the player stands |

## Saved pictures

Home and the Worlds list show pictures of the player's own Saves. They are still pictures, not a live view.

- **What is in a picture:** the player's view at the moment they leave. No menu, no hotbar, no Ghost, no crosshair, no debug panel.
- **When it is taken:** when the player leaves a Save, by "Save and quit" or by closing the game. After a crash the older picture stays.
- **How many:** the last three for each Save. Home fades between the three of the last Save played. The list shows the newest.
- **Where they are kept:** on the player's own PC, outside the Save, in `pictures/<save id>/` in the game's data folder. They are the player's view, so they are not in Backups, not in exported files and not sent to other players.
- **Deleted Saves:** the pictures stay as long as the Save does, 30 days. A duplicate gets a copy. An imported Save, or one made from a Backup, has none until the player first leaves it.
- **No picture:** before the first Save, and for a Save without one, the game shows a picture of a Planet from orbit that ships with it.
- **Cost:** reading back and encoding the picture must not stop the frame. A picture is at most 1920 × 1080.

## Screens

### Intro

- About 5 seconds: the Planet from space, a fast dive, a white of cloud, the last view, then the name.
- Any key or click ends it. Reduce motion removes it.
- It never makes the player wait longer: the game prepares the last Save behind it (#598).

### Home

- Continue (with the Save's name, when it was last played and its picture), Worlds, New World, Settings, Quit.
- Without a Save there is no Continue.
- The pictures drift slowly and move a little with the pointer.

### Settings and pause

- A drawer on the right. Home or the World stays visible behind it.
- A search field narrows the dials as you type, and marks the matching words.
- Groups fold open and shut. Each dial shows a line of help.
- In play, Esc opens it, headed "Paused", with **Resume** and **Save and quit**. What Esc pauses is decided in `spec.md` (M1a, Saves).
- A change applies at once and is kept for the next start. A dial that needs a restart says so.

Which dials appear:

| Group | Dials | Kept |
|---|---|---|
| Interface | Reduce motion, Debug window (F1 in play; off shows only an fps counter) | yes |
| Graphics | Ray tracing, Ground made by, Cloud quality, level of detail, light bounce reach, Water quality | yes |
| Performance | Machine profile, thread, memory and video memory limits | yes, after a restart |
| Controls | The key bindings, shown only | `bindings.toml` |
| Developer | Picture stages, debug views, brick page settings | no |

Today only Ray tracing, Cloud quality, Ground made by, Reduce motion and Debug window are kept (`settings.toml`). Time of day, day length and Weather belong to the Save, not to Settings. Rebinding keys on screen is not part of this.

### New World

- Name, seed with **Reroll**, and Planet radius. The radius starts at what the seed would give, and the player can set it from 25 km.
- Beside the form, the Planet of that seed, drawn from its World map. The player can turn it.
- The World map takes time to make (#598 already starts it on this page). Until it is ready the globe is a plain grid and the page says what is being made.
- A new seed or radius starts the map again.

The mock-up's globe is a drawing. In the game it is the real World map. How long the player waits for it is not yet measured.

### Worlds

- The list on the left, newest played first, each with its picture.
- The chosen Save on the right: a large picture, radius, Open, Rename, Duplicate, Export, Delete, and going back to a Backup.
- Deleting shows a short message with Undo. "Deleted worlds" is a second tab.
- What these do on disk is in #63 and #184.

### Opening

- The picture of the World is not shown as a loading image. The player sees the real place, sharpening (#63).
- Until the game can draw its first view, the menu's picture stays.
- A small line at the bottom left names the stage the game is on. "You can move now" shows once, when the 25 m around the player are ready.

The mock-up imitates the sharpening with square tiles. The game needs no such effect.

## Look

### Type

| Use | Font |
|---|---|
| Headings and the game's name | Bricolage Grotesque |
| Text | Figtree |
| Numbers and seeds | JetBrains Mono |

All three are under the SIL Open Font Licence 1.1. The game ships the font files with their licences. egui's own fonts stay as the fallback, for letters these do not have.

### Colour

| Use | Colour |
|---|---|
| Background | `#0b0c14` |
| Panel | `#11121f` at 62 % |
| Text | `#f7f2e9` |
| Quiet text | `#b7b2c6` |
| Accent | `#ffb547` to `#f39a32` |
| Progress | `#5ad6c8` |
| Danger | `#ff8f85` |

### Movement

- Two curves: a soft stop for things that arrive, and a small overshoot for things the player moves (the menu marker, switches).
- Hover 0.25 s. A screen arrives in 0.55 s and leaves in 0.25 s. The drawer arrives in 0.6 s. List rows follow each other 50 ms apart.
- Between the menu and a World, blocks close over the screen and open again, about 1 s.
- A picture stays 9 s and fades to the next in 1.3 s.
- **Reduce motion** stops drifting, dust, the intro and the block wipe, and makes screen changes immediate. Fades between pictures stay.
- **Reduce motion** is `reduce_motion = true` in `settings.toml`, until the Settings screen has it.

### Shared controls

The fonts, colours, movement and controls are the `menu` module of the client (`bins/client/src/menu/`). Every screen uses them. To try each control with the mouse and the keyboard, run `client menu-test`. F1 shows the debug panel over it. The page changes no saved setting and opens no Save.

`client menu-test --frames 600` prints what a full menu costs in a frame, then closes. `client menu-test --shots <folder>` saves pictures of the page and of each control at rest, focused and under the pointer, then closes.

## Rules for every screen

- Mouse and keyboard both work: arrows move, Enter chooses, Esc goes back. The focused control is always marked.
- The layout follows the window: panels keep to its edges, at any shape from 16:10 to 21:9. It is drawn for 1280 × 720 and scales with the screen.
- The menus stay smooth while the game prepares a Save behind them.
- On a weak machine the panels may lose their blur. Nothing else changes.

## Order of building

The first menu is built before Backups, rename and delete: none of these waits for #766 or #184.

1. The look (#830) and the saved pictures (#831), side by side.
2. Home and moving between menu and play (#832), the pause drawer (#833) and the blur behind panels (#834).
3. The New World page (#835), then the intro (#836).

The full Worlds screen and the rest of the start menu stay in #63.

## Not part of this

- A live 3D view behind Home. It may replace the pictures later.
- The hotbar and Edit HUD (#151), menu sounds (Sound tickets), gamepad, rebinding on screen, other languages.
- Multiplayer screens (#693) and the Solar system's advanced options on New World (#603, M8).
