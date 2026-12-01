# UI guide

How the PrintNinja interface is put together, so new screens match the rest.

Read this before adding a page or a component. The code is the source of truth: where this
guide names a file, open it for the exact behaviour.

## Contents

1. [Principles](#principles)
2. [Where things live](#where-things-live)
3. [App shell and navigation](#app-shell-and-navigation)
4. [Pages](#pages)
5. [Tokens, type and shape](#tokens-type-and-shape)
6. [Status vocabulary](#status-vocabulary)
7. [Components](#components)
8. [Feedback and states](#feedback-and-states)
9. [Forms](#forms)
10. [Dialogs and sheets](#dialogs-and-sheets)
11. [Table or card?](#table-or-card)
12. [Density](#density)
13. [Branding](#branding)
14. [Responsive and touch](#responsive-and-touch)
15. [Accessibility](#accessibility)
16. [Copy and translation](#copy-and-translation)
17. [Page checklist](#page-checklist)
18. [Tests that guard the UI](#tests-that-guard-the-ui)
19. [Windows and Android](#windows-and-android)
20. [Known gaps](#known-gaps)

## Principles

- Restrained and legible. Teal marks the brand and the active place; it is never used for success or failure.
- Light is the default theme. A dark token set lives in `src/index.css`
  (`data-theme="dark"` on `<html>`); theming always goes through tokens, never
  `dark:` Tailwind classes.
- State is always colour **and** icon **and** word.
- Sentence case. Buttons name the action ("Save changes", "Publish template"), and the toast repeats the verb.
- Printing is physical, so anything that sends a job or deletes data names the thing and asks first.
- The app keeps working when the network does not. Printing and local editing never wait for the share service.

## Where things live

| What | Where |
|---|---|
| Routes and start-up order | `src/App.tsx` |
| Providers (query client, prefs, toaster) | `src/main.tsx` |
| Pages | `src/pages/` |
| Shared components | `src/components/` |
| Designer pieces | `src/components/designer/` |
| Primitives (shadcn style, built on Radix) | `src/components/ui/` |
| Navigation list and "G then key" shortcuts | `src/lib/shell/nav.ts`, `src/lib/shell/useGlobalShortcuts.ts` |
| Colours, density, base styles | `src/index.css` |
| Tailwind theme (`h-control`, status colours) | `tailwind.config.ts` |
| Appearance and branding settings | `src/lib/prefs/` |
| Translations | `src/lib/i18n/index.ts` |
| Live component reference (dev only) | `src/pages/UiKit.tsx`, served at `/__ui` |

Libraries in use: Tailwind CSS, Radix UI primitives, `lucide-react` icons, `sonner` toasts,
`@tanstack/react-table`, `cmdk` (command palette), `react-i18next`. Use these rather than
adding a second library for the same job. Join class names with `cn()` from `src/lib/utils.ts`.

## App shell and navigation

### Start-up order

`AuthGate` → first-run `Onboarding` → `Layout` with the routes.

- **AuthGate** shows a spinner while it checks the session, `SignInScreen` when there is no
  valid session, and `ServerUnreachableScreen` (Retry, Change server) when the share service
  cannot be reached at start-up. Nothing inside it is mounted until the server accepts a session.
- Once the app has opened, the gate never blocks on the network. If the server drops, printing
  and local editing carry on. Only a 401 or an explicit sign-out brings the sign-in screen
  back, and the app stays mounted but hidden, so unsaved edits are still there after signing in.
- Because the tree survives logout→login, mount-time session reads go stale: any component
  showing who is signed in must reload on `printninja:session-started` (broadcast by the
  login/register funnel, the mirror of `session-ended`). Forgetting this shows the old
  session after signing in again.
- **Guest entry.** `SignInScreen` offers "Continue as guest", which swaps the
  card to a guest step (name field, Back, Continue): no account, no session,
  the app opens session-less, and the
  handle (plus guest mode) is remembered in localStorage across
  restarts; any real sign-in clears both, so the next session end
  returns to the sign-in screen. Share-dependent views keep
  their existing signed-out states — nothing branches on guest mode
  except the gate greeting.
- **Onboarding** is for operators only: three steps and two buttons, "Start printing" (opens
  `/print`) and "Set up this workstation" (opens `/settings?section=setup`). Printer, template
  and sharing setup is an admin job and lives in the Settings checklist.

### Layout

`src/components/Layout.tsx` is the only shell. Pages render inside it and never draw their own
top bar or sidebar.

- **Top bar** (48 px): logo and app name (from branding), search field that opens the command
  palette, status badges, help button. Badges are one per switch that changes how the app
  behaves while it is on, each linking to where it turns off. Their state comes from one hook,
  `useShellStatus` (`src/lib/shell/useShellStatus.ts`), which refreshes on route change, window
  focus, API start/stop and every `writeSetting` (the `setting:changed` event):
  - **LAN** (danger) or **API** (success): the local API server. LAN means anyone on the
    network can reach it.
  - **Sharing** (info): this PC is live as a renderer for phones (server running and on the LAN).
  - **Via PC** (info): this phone prints through a paired PC.
  - **Private network open** (warning): "Block private IPs" is switched off.
  - The share-service sign-in and sync badges, the update badge, search and help.

  Add a badge here when a new switch changes behaviour and the person could forget it is on.
  A single failed status read keeps the last known badge; it only disappears after three in a row.
- **Sidebar** (desktop, `md` and up): grouped by the job being done, collapsible to icons.
  The collapsed state is remembered in `localStorage`.
- **Bottom bar** (phones): Print, History, Templates and Printers, plus a More button for the rest (Designer, Devices, Automation, Settings). Labels match the sidebar.
- **Main area**: `<main id="main">`, content capped at 1600 px, with a "Skip to content" link
  as the first focusable element.

### Navigation list

`src/lib/shell/nav.ts` is the single list the sidebar, bottom bar, command palette and
shortcut help all read.

| Group | Items |
|---|---|
| Work | Print, History |
| Build | Designer, Templates |
| Admin | Printers, Automation, Settings |

Groups follow the job someone is doing, not the feature list. The Designer is active on both
`/` and `/template/:id`.

### Keyboard shortcuts

| Keys | Action |
|---|---|
| `Ctrl+K` / `⌘K` | Open the command palette (pages, "New label template", "New document template", "Reprint last job", up to 50 templates) |
| `?` | Show the shortcut list |
| `G` then a letter | Go to a page: `P` Print, `H` History, `D` Designer, `T` Templates, `R` Printers, `A` Automation, `S` Settings |

Letter shortcuts never fire while typing in an input, textarea, select, editable element or
the code editor. "Reprint last job" asks for confirmation before it prints.

### Adding a page

1. Create the page in `src/pages/` with a `PageHeader`.
2. Add its `<Route>` in `src/App.tsx`.
3. Add an entry to a group in `src/lib/shell/nav.ts` with an icon, a label key and an unused
   shortcut letter. The sidebar, palette and shortcut list pick it up.
4. Add the `nav.*` label key in `src/lib/i18n/index.ts`.
5. Add the route to `ROUTES` in `src/test/smoke.test.tsx`.

## Pages

| Route | Page | Main building blocks |
|---|---|---|
| `/` and `/template/:id` | Designer | `PageHeader` with `DesignerToolbar` (New, template-name field, Save, Public/Private switch with sync id; read-only copies hide Save and the switch). On phones the page is `PhoneDesignerViewer`: a section picker (**Preview**, **Sample data**, **README**, **Code**, **Details**) with a sticky Save; sample data and the HTML/CSS code are editable in plain textareas, label templates add **Edit values** for a text/barcode value, and the header's **More** menu carries the Public/Private switch (publish to the server) and version history, as the desktop toolbar does (see [Responsive and touch](#responsive-and-touch)). At `lg` and up a workspace that fills the viewport: `ControlsAccordion` (Templates, Page Setup, Helpers, Custom input), `EditorPane` (tabs **HTML**, **CSS**, **README**, **Sample data**) and `CanvasWorkspace` (toolbar with Fit/zoom, then `CanvasPane`), the last two split by a draggable `ResizableHandle`. Below `lg`: a Settings sheet, then tabs **Canvas**, **Code** (`CodeEditors`), **README** and **Sample data**. An empty account holds `Loading…`, then an `EmptyState` with the New action. **New Template** is a two-step dialog — pick a starter pack (Receipt, Delivery Slip, Invoice, Shipping Label, Kitchen Ticket, Blank), then name the copy — and the pack's body becomes the created template; the last-used pack is remembered for the next time |
| `/templates` | Templates | Tabs **Mine**, **Saved**, **Community**. Mine and Saved are `DataTable`s (phones use cards with a row menu); Community is a card gallery with sort and a preview dialog. Saved rows offer Print, Clone (your own timestamped copy under Mine; PC/tablet only) and Remove; Community rows offer a save star. The header **New** dropdown works on phones too and picks Label or Document; **Import label** reads a `.pn-label.json` file; a label row's menu offers **Export … to a file** (name, scene JSON, notes) |
| `/print` | Print | "Print job" card (printer, template, test data, data URL, copies), a live preview, and a banner that says "Print sent" or "Print failed". The rarely-used options sit behind one **Advanced options** fold (closed by default, its header shows the current values, e.g. "Portrait · Fit page · A8"; the open/closed state is remembered): orientation, fit mode, paper size, page range, margins, grayscale, HTTP method + pages, and the test-page button. On Android an unpaired phone still prints to thermal printers; choosing a PDF printer without a pair blocks the print with a **Pair a PC** action |
| `/pair` | Pairing | `PairingGate` as a route (not a whole-app block): greets the session or guest handle, pairs over LAN via `DevicesCard`, then returns to where the person came from. With PC sharing on, `DevicesCard` also offers a **Nearby PCs** mDNS scan: tapping a PC fills its address, then the person enters the 8-character code. Unpaired Android phones can browse the app and print to thermal printers; a pair is needed only for PDF |
| `/printers` | Printers | `DataTable` of printers with their status, grouped in tabs (**All**, Network, USB, Bluetooth, System); the header offers Refresh, **Scan system** and **Add printer** (side sheet). The sheet opens on one **Detected devices** block with a single **Rescan** and one collapsed row per source that shows only its count: **Found on this computer** (OS print queues, **Fill** only, with a visible note on queues that offer no PDF datatype), **Found on this network** (mDNS-discovered IPP / Raw TCP rows) and, on Android with the connection type **Bluetooth**, **Paired Bluetooth printers** (the phone's bonded devices, plus **Open Bluetooth settings**). A row opens on demand and lists its devices; network and Bluetooth rows offer **Fill** (prefill the form) and **Add** (save it straight away). While **editing** a printer the block is hidden behind **Choose from detected devices instead**, and rows offer **Fill** only, so a click cannot create a second printer. Below the name, connection, language and address fields, **Advanced** folds paper width, DPI and the TSPL label gap (its header shows the current values and it opens itself when a folded field fails validation); a driverless Bluetooth address is checked against the MAC / COM shapes the backend accepts, and a USB port typed there is flagged at once. The footer with **Save printer** stays pinned while the form scrolls |
| `/history` | History | `DataTable` of jobs with `JobStatusBadge`; reprint, retry and delete, one at a time or in bulk, with a confirmation |
| `/settings` | Settings | Sections opened with `?section=`: `setup` (checklist), `profile` (signed-in account, password, sign out; opened by the top-bar user badge and by the account row in the phone More sheet), `general` (appearance, branding, density), `background`, `share` (labelled **Account & sync**: the share service URL and sign-in), `data` (labelled **Data & network**: allowed domains and private-IP blocking), `retention`, `diagnostics`. `&field=<id>` scrolls to and flashes a control. An unknown section opens General. The local API server is not here; it lives on Automation |
| `/devices` | Devices (one name on every platform) | `DevicesCard`, one half per device: on a PC the provider half (share switch, pairing window with 8-character code and countdown, the paired-device list with rename / remove / per-device print toggle, guest invites); on a phone the consumer half (type the 8-character code — the PC is found on its own via the **Nearby PCs** mDNS scan or a typed address — plus a list of paired PCs to test and remove). On Android also `PrintViaPcCard`: **Print via PC** sends the job to a paired PC. `?field=<id>` scrolls to and flashes a control. Old `/automation?tab=phones` links redirect here |
| `/automation` | Automation | Tabs opened with `?tab=`: `server` (port, start/stop, **Network access**: LAN access and start at launch), `explorer` (try the API), `links` (trusted deep-link sources). `&field=<id>` scrolls to and flashes a control. A missing or unknown tab opens `server` |
| `/printer-probe` | Printer probe | Developer tools only (Settings → Diagnostics → **Developer tools**; with the switch off the route redirects to `/`). Choose a printer, tick test jobs grouped by ESC/POS, ZPL, TSPL and CPCL (each group has **Select all**), and **Run**. Jobs go out one at a time on the raw send path; after each, a card asks whether the job tagged T01, T02, … printed (**Yes**, **Nothing came out**, **Printer shows an error**). A printer error waits for a restart before the next job; a failed send can be skipped. The end summary lists what printed and can be copied. The catalog lives in `src/pages/printer-probe/catalog.ts`; the raw console (`/raw-console`) is the same switch's other page, for hand-written bytes |
| `/__ui` | UI kit | Development only; not in production builds |

Unknown paths redirect to `/`.

On the label track the same workspace hosts `SceneDesigner`: the controls
aside holds Page Setup (media kind and size), Sample data and the template's
data fields; a resizable inspector has **Elements**, **Selected element**,
**README** and **Preview** tabs; and the canvas uses the shared `ZoomStage`
(Fit, zoom, touch gestures). The canvas toolbar carries Undo/Redo, the
printer picker with its dpi, the **Prepared preview** switch and a refresh
button. The prepared result redraws on edits when the switch is on, and is
shown as page-labelled bitmaps with a mm size and a Details fold.

The Selected element tab's barcode picker offers Code 128/39/93, EAN-13,
EAN-8, UPC-A, ITF and Codabar (QR is a separate element). Text longer than its
box wraps onto further lines in both the canvas and the printed raster path.
A font uploaded in Settings → General can be chosen for label text; it is
shaped and previewed with the uploaded file, and labels that use it print as
raster at the printer's DPI.

On tablets the label track uses the same sticky tabs as the document
designer — Canvas, Elements, Selected element, README and Preview — with
Page Setup, Sample data and Fields in the settings sheet. On phones it uses
the viewer's section picker: Preview, Sample data, Edit values and README.
A phone can change sample data and a text or barcode element's value; the
Preview section switches between filled sample values and raw template fields,
like the tablet and desktop canvas. Page setup, geometry and adding elements
stay on a computer.

## Tokens, type and shape

All colours are CSS variables in `src/index.css` (HSL triplets, so opacity modifiers work),
exposed as Tailwind colours in `tailwind.config.ts`. Use these, never raw palette classes
(`emerald`, `amber`, `slate`…) and never hex values in components.

### Surface and text

| Token | Value | Use |
|---|---|---|
| `foreground` | `#14252B` | Body text |
| `background` | `#F4F7F7` | App surface |
| `card` | `#FFFFFF` | Cards, tables, dialogs, top bar, inputs |
| `popover` | `#FFFFFF` | Menus, tooltips |
| `muted` / `secondary` | `#EBF0F0` | Quiet fills (skeletons, icon tiles, secondary buttons) |
| `muted-foreground` | `#44575D` | Secondary text |
| `border` | `#D6E0E0` | Dividers and card borders (decorative) |
| `input` | `#7A8C91` | Form-control borders (3:1 against the surface) |
| `primary` | `#0F6B6B` | Primary actions, focus ring, active nav, links |
| `highlight` | `#531FAD` (dark: `#A87EF1`) | Non-status accent: "new", "recommended", one-time brand moments. Never a state — its violet sits off every status hue |
| `accent` | `#E3F1F0` | Selected row, active nav background, hover on quiet controls |
| `ring` | `#0F6B6B` | Focus ring |
| `destructive` | `#B42318` | Destructive buttons and form errors |

`*-foreground` tokens pair with their background (`primary-foreground` is white).

### Status colours

Each state is a text colour on its own tint. Use them through `StatusBadge`, not by hand.

| Tone | Text | Tint |
|---|---|---|
| `success` | `#3B6D11` | `#EAF3DE` |
| `warning` | `#9A5B00` | `#FDF1DC` |
| `danger` | `#B42318` | `#FDE8E6` |
| `info` | `#0F6B6B` | `#E3F1F0` |
| `neutral` | `#44575D` | `#EBF0F0` |

`info` shares the brand teal, so an info state never means "good" or "bad". Success and
failure always use green and red, together with an icon and a word.

`highlight` is the one accent that is **not** a status. It marks attention — a "New"
badge, a one-time first-print line — and never a state, so a state UI that needs a
colour always comes from the table above.

Contrast pairs are asserted in `src/test/tokens.test.ts`; change a token and that test tells
you if it broke AA (4.5:1 for text, 3:1 for control borders and the focus ring).

### Type

IBM Plex Sans for the UI, IBM Plex Mono for IDs, addresses, JSON, code and `kbd` (bundled via
`@fontsource`, so it works offline). Body text is 14 px with a 1.5 line height. Sizes in use:

Japanese pairs IBM Plex Sans with the platform's own CJK face — Yu Gothic UI / Meiryo on
Windows, Noto Sans CJK JP on Android (the `sans` stack in `tailwind.config.ts` and the
`body` rule in `src/index.css` both list them; nothing is bundled, the target platforms
ship the fonts). `src/index.css` also carries the Japanese rules, scoped to
`html[lang="ja"]` (i18n keeps `lang` in step with the UI language):

- body line height rises to 1.7 — CJK reads better with more air;
- `text-transform: uppercase` is off, and letter-spacing is zeroed on every
  tracking utility (named and the arbitrary `max-md:` values) — those Latin
  display treatments look wrong on Japanese text;
- translated **labels** wrap instead of truncating (two-line cap where the
  control needs one); user **data** (names, handles, addresses) still truncates
  with `min-w-0` + `truncate`, because it can be arbitrarily long in any language.

| Class | Size | Use |
|---|---|---|
| `text-xs` | 12 px | Badges, hints, table meta, keyboard hints |
| `text-sm` | 14 px | Body, controls, table cells |
| `text-base` | 16 px | Card titles, dialog titles, empty-state titles |
| `text-xl` | 20 px | Page title (`PageHeader`), welcome screen |

Tables use tabular numerals. Do not add other sizes. The only app UI that does is a code sample in Settings (`text-[11px]`); print templates have their own CSS and are not part of this scale.

### Shape and elevation

The base radius is `--radius: 6px`. Tailwind's radius classes derive from it:

| Class | Size | Use |
|---|---|---|
| `rounded-lg` | 6 px | Cards, tables, dialogs |
| `rounded-md` | 4 px | Buttons, inputs, selects, menu items |
| `rounded-sm` | 2 px | Badges and status pills |

Cards and tables have a border and no shadow. Only overlays (dialogs, sheets, menus, toasts,
tooltips) get a shadow, over a 80% black backdrop.

### Motion and focus

- Keyboard focus is a 2 px ring in `ring` with a 2 px offset on every element, including ones
  without a ring utility.
- `prefers-reduced-motion` shortens all animation and transitions. The spinner in
  `StatusBadge` only spins under `motion-safe`.

## Status vocabulary

Every job, template and printer state comes from one table in `src/components/StatusBadge.tsx`.
Add new states there, not in pages.

| State | Tone | Icon | Used for |
|---|---|---|---|
| `success` | Success | Check circle | Printed |
| `failed` | Danger | X circle | Failed |
| `queued` | Warning | Clock | Queued, To do |
| `printing` | Info | Spinner | Printing |
| `cancelled` | Neutral | Ban | Cancelled |
| `draft` | Warning | Pencil | Draft, unpublished changes |
| `published` | Success | Globe | Published |
| `saved` | Info | Bookmark | Saved copy |
| `withdrawn` | Neutral | Eye off | Withdrawn by author |
| `online` | Success | Wifi | Printer or share service reachable |
| `offline` | Danger | Wifi off | Unreachable |
| `api` / `lan` | Success / Danger | Globe / Wifi | Local API server on loopback / reachable from the LAN |
| `sharing` | Info | Share | This PC is live as a renderer for phones |
| `via_pc` | Info | Monitor and phone | This phone prints through a paired PC |
| `exposed` | Warning | Shield alert | Private-IP blocking is off |

- `StatusBadge` takes a `status` key and an optional `label` override ("Done", "Yours") when
  the icon and tone fit but the word should differ. Default labels come from the `status.*`
  translation keys.
- `JobStatusBadge` is for values that come from data (`job.status`). Unknown values render as a
  neutral badge with the raw text instead of crashing.
- Show a state only when it is known: an unchecked printer or setup step says "Not checked" in
  muted text, not "Offline" or "To do".

## Components

### Shared components

| Need | Use |
|---|---|
| Page title, description, actions | `PageHeader` (one per page, the only `h1`; the primary action goes last) |
| A list the user scans, sorts, or acts on per row | `DataTable` |
| A state | `StatusBadge` / `JobStatusBadge` |
| "Are you sure?" | `ConfirmDialog`, naming the thing ("Delete template “Shipping label”?") |
| Nothing here yet | `EmptyState`, saying what happened and what to do next |
| Template sync state with the server | Visibility switch + sync id in `DesignerToolbar`; refresh control in the shell header and `SyncStatusCard` (Settings) |
| Logo with fallback | `AppLogo` |
| First-run, sign-in and unreachable screens | `Onboarding`, `SignInScreen`, `ServerUnreachableScreen` (rendered by `AuthGate` and `App`) |
| Setup progress | `SetupChecklist` (Settings → Setup) |

**`DataTable`** (wraps TanStack Table):

- `caption` is required. It is read by screen readers and not shown.
- Sorting is opt in per column with `enableSorting: true`; sortable headers are buttons with
  `aria-sort`.
- `loading` shows five skeleton rows. `empty` renders an `EmptyState` inside the table.
- `onRowActivate` makes rows focusable and activates them on click, Enter or Space; Up and Down
  arrows move between rows. Pair it with `selectedRowId`.
- `selection` adds a checkbox column with select-all and an indeterminate state.
- `maxHeight` scrolls the body and keeps the header visible; `footer` adds a summary line.
- Hide columns on small screens with `meta: { className: "hidden md:table-cell" }`.

**`EmptyState`** takes `title`, optional `description`, optional `icon` and one optional
`action`. Say what happened and what to do next, for example "No published templates yet" /
"Publish one from Designer to see it here."

**`ConfirmDialog`** takes `title`, `description`, a verb-phrase `confirmLabel`
("Delete template"), `destructive`, `busy` and `onConfirm`. Cancel sits on the left, the
action on the right. Set `destructive` for deletes.

### Primitives in `src/components/ui/`

`Button` (variants `default`, `secondary`, `outline`, `ghost`, `destructive`, `link`; sizes
`default`, `sm`, `lg`, `icon`), `Input`, `Textarea`, `Label`, `Select`, `Switch`, `Tabs`,
`Card`, `Badge`, `Dialog`, `Sheet`, `DropdownMenu`, `Table`, `Skeleton`, `Progress`,
`Separator`, `Tooltip`, and the `Toaster`.

- Use `Button` with `asChild` around a `Link` when a button navigates.
- Use `Badge` only for plain labels. For states use `StatusBadge`. The `highlight`
  variant is for non-status attention only ("New", "recommended") — a state never
  wears it.
- Icons come from `lucide-react`, sized `h-4 w-4` inside buttons and `aria-hidden="true"` when
  next to text.
- For short hints on icon buttons the app uses the native `title` attribute. The `Tooltip`
  primitive exists but nothing uses it yet.

A live reference of every primitive in every state is at `/__ui` in dev builds (`pnpm dev`).
It is excluded from production builds. When you add a shared component, add it there.

## Feedback and states

Every screen that loads data handles four states, each saying what happened and what to do:

| State | Pattern |
|---|---|
| Loading | `Skeleton` rows (the `DataTable` does this with `loading`) or a small spinner when a whole screen is waiting (sign-in check, first-run check) |
| Empty | `EmptyState` with a next action |
| Error | Inline message with a retry action, for example "Can’t reach the share service" with "Try again" |
| Offline or not configured | Say so and point to the fix ("Add a share service address in Settings"). Local features keep working. |

**Toasts** go through `src/lib/notify.ts` — nothing imports `sonner`
directly (a guard test enforces it). The `Toaster` is mounted once in
`src/main.tsx`; do not mount another.

- Success: repeat the verb ("Template exported", "Version 3 saved",
  "Unpublished"). 3 s; info 4 s; errors wait for dismissal (swipe, ✕,
  or their action button), never auto-vanish.
- A success toast is only for a result the person **cannot see on screen**
  (server-side sync, a job sent, a background change). When the change is
  visible — the saved value in the control, the row that disappeared, the
  screen switch, a copied string — there is no toast. Info toasts are for
  states no other UI shows. Errors keep their toasts.
- At most two visible; repeats replace by id. One summarized toast
  beats a loop of them.
- Phones give every toast a visible ✕ close button (`closeButton` on the
  `Toaster`): swipe-down at the bottom edge is cramped for a thumb. Desktop
  toasts dismiss by swipe.
- Error: say what failed, not just "Error" ("Template name required"). When an exception
  has a useful message, show it.
- Toasts disappear, so never put the only copy of important information in one. Errors that
  need a decision stay on the page.
- Phones sit bottom-center above the bottom nav (plus the Print bar on
  `/print`) via `--toast-offset-bottom`, which Layout measures from the
  real chrome. Open question, verify on a device: how the offset should
  react when the keyboard is open (probably hide toasts below it).

**Inline messages** use `role="alert"` and the `danger` or `destructive` text colour. A
blocking problem inside a panel can use a `danger-soft` background with a `danger` border
(see the Templates preview error).

## Forms

- Every control has a visible `Label`, or an `aria-label` when the context makes a visible one
  redundant (search fields, table checkboxes).
- Explain format and limits next to the field in `text-xs text-muted-foreground`, and link it
  with `aria-describedby`.
- On error set `aria-invalid` on the field, show the message below it with `role="alert"`, and
  link it with `aria-describedby`.
- Disable the action button while it runs and change its label (the Retry button on the unreachable screen becomes "Trying again..."). `ConfirmDialog` does this with `busy`.
- Form content in Settings is capped at `max-w-3xl` (768 px) so lines stay readable. Tables
  and the Designer use the full width.
- Controls in use: `Switch` for on or off (Print options, Settings), `Select` for a list of
  choices, and `Tabs` to switch between views of the same page (Templates, Settings, Printers).

## Dialogs and sheets

- **Dialog** for a decision or a short task: confirm, rename, preview, template
  conflicts, the two-step new-template pack chooser (see Pages, Designer).
  Default width is `max-w-lg`; wide previews use `max-w-2xl` or `max-w-3xl`.
- **Sheet** (slides in from a side or the bottom) for a longer form or a list that should
  keep the page visible behind it: the "Add printer" panel, the Designer's settings,
  history detail, and the phone print flow's template picker and layout options.
- **Sheets reserve the close-button zone.** The sheet's close button is absolutely
  positioned at `top-1 right-1` (40 px, 44 px on touch screens). So every sheet uses
  `SheetContent` with `flex flex-col gap-0 p-0`, a `DialogHeader` with
  `className="border-b p-5 pr-12"` for the title (the `pr-12` keeps the header clear of
  the button; the border separates the header from the body), and a body div
  `flex-1 overflow-y-auto p-5` that alone scrolls. Never put a bare heading in the base
  padding and scroll the whole sheet: the list slips under the close X, and the button
  itself scrolls off with the content.
- Title says what the dialog does, in the same words as the button that opened it. The close
  button and Escape always work.
- Footer: Cancel on the left, the action on the right, destructive actions in the `destructive`
  variant. On phones the footer stacks with the action on top.

## Table or card?

- **Table** when people compare rows, sort, filter, or act per row: History, Printers,
  Templates (Mine and Saved).
- **Card** only when a preview is the point of browsing: the Community gallery.
- Cards also group related content on Settings and the first-run screens.

## Density

Settings → General offers **Comfortable** (default) and **Compact**. It sets `data-density` on
`<html>`, which changes three variables:

| Variable | Comfortable | Compact | Used by |
|---|---|---|---|
| `--control-h` | 36 px | 32 px | `h-control` on Button, Input, Select, nav links |
| `--head-h` | 40 px | 32 px | Table header height |
| `--cell-py` | 10 px | 4 px | Table cell padding |

Touch screens (`pointer: coarse`) ignore Compact and keep the Comfortable sizes. Use
`h-control` / `w-control` for anything that should follow density, not a fixed `h-9`.

## Branding

Optional. Settings → General stores an app name and logo (PNG, JPEG, WebP or SVG up to 256 KB)
as the `brand_name` and `brand_logo` settings. They apply to the top bar, the window title and
the welcome screen. Leaving them empty gives PrintNinja. Read them with `usePrefs()` rather
than hardcoding the product name in new UI, and use `AppLogo` to show the logo.

### Brand moments

Small, low-key places where the brand shows up. Each is a token-based component,
never a one-off style:

- **Empty states** (`EmptyState`): the icon or logo mark sits on a brand-soft tile
  (`bg-accent`, `text-accent-foreground`) at every size.
- **Sign-in screens** (`SignInScreen`): the logo sits on a brand-soft tile in each
  view (sign-in, register, guest).
- **First print** (`FirstPrintMoment`): a one-time highlight pill — `text-highlight`
  on `bg-highlight-soft`, with a sparkle icon — that appears in the success banner
  (desktop) and success card (phone) on the person's first completed print. The
  flag lives in localStorage (`printninja-first-print-seen`); it shows once and
  never again, and blocked storage counts as already seen.
- **"New" badge** (Templates → Community): community templates published within
  14 days (`isRecentlyPublished`, `src/lib/share/recent.ts`) wear a `highlight`
  `Badge` next to their name. Own templates never show it.

## Responsive and touch

- The layout switches at the `md` breakpoint (768 px): sidebar and search field above, bottom
  bar and a search icon below.
- Top-bar badges are compact below `sm`: the icon and tone stay, the word is hidden, and the
  link's accessible name carries it. Do not rely on the word being visible on a phone.
- The sync chip's accessible name includes the visible sync word (`Synced` / `Syncing`) so it
  matches its label on `sm` and up (WCAG 2.5.3, label in name). The Automation tab strip keeps
  its three labels on one line down to 360 px; icons appear from `sm` up.
- The top and bottom bars respect the device safe areas (`env(safe-area-inset-*)`).
- On touch screens, buttons, inputs, selects and palette rows keep a 44 px minimum height,
  including the notice dismiss button and the sync chip.
- **Phones are portrait-only and vertical-only.** The Android build locks phones to portrait
  (tablets at 600 dp and up keep rotating; see [Windows and Android](#windows-and-android)).
  On phones everything is one column: no horizontal strips or pan zones, no side-by-side form
  controls, actions stacked full width. The mobile e2e spec enforces both, per route.
- **The phone Designer edits content, not layout.** Phones show
  `PhoneDesignerViewer` (documents) or `ScenePhoneView` (labels): a notice, a
  full-width section picker and a sticky Save. Sample data is editable on both
  tracks; the Code section uses plain textareas for HTML/CSS, and label templates
  add **Edit values** for a text or barcode element's value. The header's
  **More** menu offers the Public/Private switch (publishing a saved document
  template to the server, like the desktop toolbar; it waits for Save when there
  are unsaved edits) and version history. **New template** works on phones
  (Templates → New, then choose Label or Document). Page setup, geometry and
  adding elements stay on a computer, and so does **Clone**.
  The phone e2e spec checks the plain textareas and the value sheet.
- **Page names are the same on every platform:** the Devices page is
  **Devices** even on a phone (its pairing screen), Printer Setup is **Printers**,
  and the sign-in subtitle says printing still works from the PC.
- **Toasts clear on route change:** a phone carries one screen at a time, so leaving a
  page never carries its messages along.
- Test at 390 px and 1440 px, and at 125% and 150% Windows scaling (see
  [Windows and Android](#windows-and-android)).

## Accessibility

- One `h1` per page, supplied by `PageHeader`. Section headings follow in order.
- The first focusable element is the "Skip to content" link, and `main` receives focus when it
  is used.
- Active navigation uses `aria-current="page"`. Navigation regions have a label.
- Icon-only buttons have an `aria-label` (and a `title` for sighted users). Decorative icons are
  `aria-hidden`.
- Tables have a `caption`; sortable headers expose `aria-sort`.
- State is never colour alone: always an icon and a word.
- Everything works with the keyboard alone, with a visible focus ring. Dialogs trap focus and
  return it to the control that opened them (Radix does this; do not break it with custom
  portals).
- Respect `prefers-reduced-motion`.
- **One declared WCAG 2.1 AA exception: §1.3.4 Orientation.** Phones are locked to portrait
  (see [Responsive and touch](#responsive-and-touch)). The exception requires sign-off before
  shipping: it holds because the layout is vertical-only, so nothing in the app loses
  function in a fixed orientation. Revisit the sign-off whenever a phone surface could
  depend on width.

## Copy and translation

- Sentence case everywhere. Buttons are verbs naming the result. Dialog titles name the thing
  being changed. Errors say what happened and what to do next.
- The app ships English (`en`) and Japanese (`ja`). Strings live in
  `src/lib/i18n/locales/en.ts` and `src/lib/i18n/locales/ja.ts`; `src/lib/i18n/index.ts` wires
  them up. Every user-visible string uses a `t()` key. Do not mix a key and a literal in the
  same sentence.
- The language is the saved choice (Settings → General → Language, stored in `localStorage`),
  otherwise the system language, otherwise English. `<html lang>` follows it.
- `ja.ts` is typed against `en.ts`, and `src/test/i18n.test.ts` fails when a key is missing or a
  `&#123;&#123;placeholder&#125;&#125;` is dropped. Add every new key to both files in the same change.
- Write strings so word order is up to the translation: pass whole values (`&#123;&#123;count&#125;&#125;`,
  `&#123;&#123;name&#125;&#125;`) and do not build sentences from fragments in code. English-only helpers such as
  `plural` and `verb` are ignored by `ja`.
- Errors from Rust commands and the share client are shown through `describeError()`
  (`src/lib/errors.ts`), never `String(e)`. It reads the serialized `AppError` variant
  (`{ NotFound: "…" }`), maps known messages to `errors.*` keys, and shows anything unmapped
  as-is. To translate a new Rust message, add a row to `PATTERNS` in that file and the key to
  both locale files. The Rust wording is the lookup key, so changing it means updating the row.
- To add another language: create `locales/<code>.ts` typed as `Translation`, register it in
  `resources` and `SUPPORTED_LANGUAGES`, and add a font fallback if the script needs one.

## Page checklist

- `PageHeader`; semantic tokens and `StatusBadge` only.
- Loading, empty, error, and offline states each say what happened and what to do.
- Destructive actions name the item and ask first.
- Toasts repeat the verb; errors say what failed.
- Works at 390 px and 1440 px, and at 125% and 150% Windows scaling.
- Full keyboard path, visible focus, names on icon-only buttons.
- Added to the navigation list, the shortcut letter is unused, and the route is in the route
  smoke tests, which run axe on every page.
- Shown in `/__ui` if it adds a shared component.

## Tests that guard the UI

All run with `pnpm test` (Vitest) and in `pnpm check`; the e2e row runs with `pnpm e2e`. A
failing one blocks the release.

| Test | What it enforces |
|---|---|
| `src/test/noRawColors.test.ts` | No raw palette classes (`bg-emerald-500`, `text-slate-600`…) in `src/pages` or `src/components`. It does not catch arbitrary values like `bg-[#fff]`, so review those by eye |
| `src/test/tokens.test.ts` | Contrast pairs meet AA in both themes; the stylesheet defaults to light and declares the dark set on `data-theme="dark"` with its own `color-scheme` |
| `src/test/smoke.test.tsx` | Every route renders in the shell with no console errors, exactly one `main`, an `h1`, and no axe violations. Colour contrast and landmark-region rules are off because jsdom has no layout; contrast is covered by `tokens.test.ts` |
| `src/test/components.test.tsx` | `StatusBadge` (word and icon for every state), `PageHeader`, `DataTable` (sorting, keyboard, loading, empty) and `ConfirmDialog` |
| `src/test/shell.test.tsx` | Navigation groups, unique go-to keys, `Ctrl+K`, `G` then a letter, the help dialog, and that nothing fires while typing |
| `src/test/android-theme.test.ts` | The Android theme patch gives light bars and is safe to run twice |
| `src/test/android-orientation.test.ts` | The Android orientation patch locks the phone to portrait, leaves tablets free, and is safe to run twice |
| `e2e/tests/mobile.mobile.e2e.ts` | Phone layout per route: no sideways scroll, 44 px tap targets, vertical-only (no horizontal-overflow container in `main`, no side-by-side data-entry controls), screenshot baseline and axe |

When you add a page, add it to `ROUTES` in the smoke test. When you add a status, the
`StatusBadge` table is the only place to change.

## Windows and Android

- **Windows:** `tauri.conf.json` forces the light window theme and sets a matching background
  (`#F4F7F7`), so the title bar is light whatever the OS theme is. The window title follows the
  app name from branding.
- **Android:** the project in `src-tauri/gen/android` is generated. After `tauri android init`,
  run `node scripts/patch-android-theme.mjs` (`scripts/release-local.mjs` does this) for light status and navigation
  bars, and `node scripts/patch-android-orientation.mjs` to lock phones to portrait while
  tablets at 600 dp and up keep rotating.
- **Scaling check (manual):** screens must stay usable at 125% and 150% Windows scaling.
  `scripts/capture-screens.mjs` takes screenshots of every route:
    1. `pnpm dev` in one terminal.
    2. In another, once: `npx playwright install chromium` (Playwright is not a project
       dependency, so install it where you run the script).
    3. `node scripts/capture-screens.mjs` for desktop (1440 × 900) and phone (390 × 844), or add
       `--dpi` for 1080p and 768p screens at 125% and 150%. Screenshots go to `docs/ui-baseline`
       unless you pass another folder.
    4. Look for clipped text, hidden buttons and overflowing tables.

## Known gaps

Be aware of these before copying existing code:

- Quotes in toasts and titles are mixed: some use plain `"` and some use curly “ ”.
- Some fixed English strings sit inside shared components (`ConfirmDialog` default "Cancel",
  `Dialog` close label, `DataTable` checkbox labels), so they do not translate yet.
- `Tooltip` and `Progress` exist as primitives but nothing uses them yet; the app uses native
  `title` hints.
- The big pages (Settings, Print, Designer, PrinterSetup) are thin shells composing
  section components in `src/pages/{settings,print,designer,printer-setup}/`. Keep it that
  way: a page stays under ~300 lines, and new behaviour goes in a section component or a
  small state hook, not the shell.

## Finding a setting

Every control that has a switch or field someone might hunt for is in the command palette
(`Ctrl+K`): Settings controls from `src/lib/shell/settingsSearch.ts`, Automation controls from
`src/lib/shell/automationSearch.ts`. Selecting one opens its page and tab and flashes the control
(`useFlashField`, which retries for about two seconds when the card loads late). When you add a
control, give it a stable DOM `id`, add an entry with English lowercase keywords, and keep a
control in exactly one place. If two screens are related, link them (see the **Network access**
note on the API server tab) instead of duplicating the switch.
