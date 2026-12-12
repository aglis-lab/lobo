---
title: Widget catalog
description: Every ready-made widget in Lobo, grouped like the Material 3 component catalog.
---

Lobo implements all 28 entries of the
[Flutter Material 3 component catalog](https://docs.flutter.dev/ui/widgets/material), plus
layout, scrolling, media and animation widgets. Every widget below supports mouse, touch and
keyboard focus, and the interactive ones publish accessibility semantics.

The names and fields follow Flutter, so Flutter's documentation is a good second reference. The
default colors come from the shadcn/ui Zinc palette (see [Theming](/docs/guides/theming/)).

To see them all running, clone the repository and run `cargo run --example gallery`.

## Material components

### Actions

| Catalog entry | Lobo widgets | Notes |
| --- | --- | --- |
| Common buttons | `ElevatedButton`, `FilledButton` (`tonal: true`), `OutlinedButton`, `TextButton` | Optional `icon`, hover/press animation, disabled when `on_pressed` is `None`, semantic `Button` role + click action. |
| FloatingActionButton | `FloatingActionButton` | `FabSize::Small / Regular / Large`. |
| Extended FloatingActionButton | `FloatingActionButton { label: ... }` | Setting `label` renders extended pill layout. |
| IconButton | `IconButton` | `Standard / Filled / FilledTonal / Outlined`. |
| SegmentedButton | `SegmentedButton`, `ButtonSegment` | Single or multi selection, `empty_selection_allowed`. |

### Communication

| Catalog entry | Lobo widgets | Notes |
| --- | --- | --- |
| Badge | `Badge` | Dot or count/text label, `hidden`. |
| ProgressIndicator | `LinearProgressIndicator`, `CircularProgressIndicator`, `Spinner` | Determinate and animated indeterminate modes. |
| SnackBar | `SnackBar`, `SnackBarAction`, `ScaffoldMessenger` | FIFO queue with auto-dismiss timer (`ScaffoldMessenger::of(cx)`), safe-area aware, auto-installed by `App`. |
| Tooltip | `Tooltip` | Hover, touch, and focus floating bubble working on focusable and non-focusable widgets. |
| Banner | `MaterialBanner` (`Banner`) | Leading icon, message content, action row, divider. |

### Containment

| Catalog entry | Lobo widgets | Notes |
| --- | --- | --- |
| AlertDialog | `AlertDialog`, `show_dialog` | Click-blocking scrim, modal Tab focus trapping, Escape/Back/outside-tap dismissal, assertive live-region accessibility. |
| Bottom sheet | `BottomSheet`, `show_modal_bottom_sheet` | Standard and modal sheets with drag handle, click-blocking scrim, and focus trap. |
| Card | `Card` | `Elevated / Filled / Outlined`, `color`, `margin`. |
| Divider | `Divider`, `VerticalDivider` | `height`/`width`, `thickness`, `indent`, `end_indent`, `color`. |
| ListTile | `ListTile`, `CheckboxListTile`, `SwitchListTile`, `RadioListTile` | Leading, title, subtitle, trailing, `on_tap`, `selected`, `disabled`, plus toggleable list tile variants. |
| Expansion | `ExpansionTile`, `ExpansionPanel`, `ExpansionPanelList` | Collapsible rows and controlled accordion lists. |

### Navigation

| Catalog entry | Lobo widgets | Notes |
| --- | --- | --- |
| AppBar | `AppBar`, `SliverAppBar` | Standard small app bar plus scroll-collapsing medium/large `SliverAppBar`. |
| BottomAppBar | `BottomAppBar` | Bottom action bar. |
| NavigationBar | `NavigationBar`, `NavigationDestination` | Indicator pill, selected icon, semantic annotations. |
| NavigationDrawer | `NavigationDrawer`, `NavigationDrawerDestination` | Modal (`Scaffold::drawer` with click-blocking scrim & focus trap) or permanent in a `Row`. |
| NavigationRail | `NavigationRail`, `NavigationRailDestination` | Compact and `extended: true` (256px) modes, `leading`, `trailing`. |
| TabBar | `TabBar`, `Tab`, `TabBarView` | Primary & `secondary: true` styles, `is_scrollable: true` horizontal scroll support. |
| Routes | `Navigator`, `NavigatorController`, `Hero` | Route stack (`push`, `push_named`, `push_replacement`, `pop`, `pop_until`), system Back handling, shared-element `Hero` transitions. |

### Selection

| Catalog entry | Lobo widgets | Notes |
| --- | --- | --- |
| Checkbox | `Checkbox` | Standard and `tristate: true` (`tri_value: Option<Option<bool>>`, indeterminate dash). |
| Chip | `Chip`, `ActionChip`, `FilterChip`, `ChoiceChip`, `InputChip` | Filter, choice, action, and deletable input chips. |
| DatePicker | `CalendarDatePicker`, `DateRangePicker`, `show_date_picker`, `Date`, `DateRange` | Calendar picker, date range picker, and modal dialog helper. |
| Menu | `MenuAnchor`, `MenuItemButton`, `DropdownMenu`, `PopupMenuButton`, `MenuBar`, `SubmenuButton` | Outside-tap and Escape/Back dismissal, keyboard navigation, cascading menu bars. |
| Radio | `Radio` | Accessible radio group selection. |
| Slider | `Slider`, `RangeSlider`, `RangeValues` | Mouse/touch/keyboard dragging, divisions snapping, value label pill popup, dual-thumb range slider. |
| Switch | `Switch` | Animated thumb transition + semantic `Switch` role. |
| TimePicker | `TimePicker`, `show_time_picker`, `TimeOfDay` | 12h/24h input fields plus modal dialog helper. |

### Text inputs & Forms

| Catalog entry | Lobo widgets | Notes |
| --- | --- | --- |
| TextField | `TextField`, `TextFieldVariant`, `TextInputType` | Single-line & multi-line (`max_lines`, `min_lines`), caret movement (arrows, Home/End, word jumps, Up/Down), Shift/click/double-click/triple-click/drag selection, clipboard (Cmd/Ctrl+C/X/V), IME preedit & commit, soft keyboard hints, `error_text`, `helper_text`, `obscure_text`, `max_length`. |
| Form | `Form`, `FormController`, `TextValidator` | Subtree field registration, inline validation errors, `validate()` and `reset()`. |
| Search | `SearchBar`, `SearchAnchor` | Pill search input and live filtered suggestions dropdown. |

## Beyond the Material catalog

- **Layout & Scroll**: `Row`, `Column`, `Stack`, `Positioned`, `Align`, `Center`, `SizedBox`, `Expanded`, `Flexible`, `Spacer`, `Wrap`, `Container`, `Grid` / `TaffyBox`, `ListView`, `ListViewBuilder` (virtualized), `GridView` (virtualized), `SingleChildScrollView`, `Scrollbar`, `ScrollController`, `RefreshIndicator`, `Carousel`.
- **Media, Visuals & Interaction**: `Image` (`ImageSource::{Data, PngBytes, File}` with off-thread PNG decoding), `CircleAvatar` (`Avatar`), `Opacity`, `ClipRRect`, `MouseRegion`, `GestureDetector`, `Dismissible`, `Draggable`, `DragTarget` (typed payloads via `lobo::drag`), `PointerListener`, `CustomPaint`.
- **Data & Flows**: `DataTable` (`DataColumn`, `DataRow`, `DataCell`, sortable headers), `Stepper` (`Step`).
- **Implicit Animations**: `AnimatedContainer`, `AnimatedOpacity`, `AnimatedSwitcher`, `AnimatedValue`, `AnimatedSpring`.
- **Platform & Accessibility**: `App`, `Scaffold`, `Theme`, `MediaQuery`, `SafeArea`, `Overlay`, `ModalBarrier`, `Semantics`.
